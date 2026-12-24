//! The windows of one view as script sees them: the page and its frame documents, by id, with
//! their parents, the iframe elements that show them and their origins; and the messages and
//! iframe `load` events on their way between them.
//!
//! Each window's script context has its own [`ContextWindows`] (see `lode_js::dom::windows`).
//! Nothing is delivered while a script runs: `postMessage` only queues, and `View::pump` hands
//! queued work to the target's context (see [`crate::View`]'s `deliver_windows`). The origin
//! check happens at delivery, against the target document's origin as the host computed it
//! (`Origin` values, never URLs: a sandboxed `srcdoc` frame has its parent's URL and an opaque
//! origin). A window whose document was replaced or whose frame was removed is gone: work for it
//! is dropped.
//!
//! The tree also keeps each window's user activation (HTML "user activation"): a gesture in a
//! document activates its window, every ancestor and every same-origin descendant, and the first
//! API that uses transient activation consumes it in every window of the tree (see
//! [`WindowTree::notify_activation`] and [`WindowTree::consume_activation`]). Host grants are
//! still asked with the requesting window's own origin.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    time::{Duration, Instant},
};

use lode_dom::{Document, NodeId};
use lode_js::dom::windows::{
    BlankFrame, Message, MessageEventInit, TargetOrigin, WindowId, WindowsHost,
};
use lode_js::{Agent, LoopLimits, WeakAgent};
use lode_net::Origin;
use url::Url;

use crate::frames::{
    self,
    early::{Early, Nursery},
};

/// Messages (and iframe `load` events) that can wait for delivery; more are dropped.
pub(crate) const MAX_QUEUED: usize = 4096;

/// The most that the queued messages may charge together.
const MAX_QUEUED_BYTES: usize = 64 << 20;

/// Messages delivered in one pump; the rest wait for the next.
pub(crate) const MAX_DELIVERED_PER_PUMP: usize = 64;

/// The window tree of a view, shared by the view and every script context in it.
pub(crate) type Tree = Rc<RefCell<WindowTree>>;

#[derive(Default)]
pub(crate) struct WindowTree {
    // Target proxy -> its one local peer and a bounded outbox.
    remote: HashMap<WindowId, (WindowId, Vec<String>)>,
    dialogs: u8,
    next_port: u64,
    ports: HashMap<u64, Port>,
    permissions: Option<PermissionHandler>,
    next: WindowId,
    /// The windows of iframes, by the parent window and the element there. A frame has its
    /// window from the first time a script or a document asks for it, and keeps it while its
    /// documents come and go.
    frames: HashMap<(WindowId, NodeId), FrameWindow>,
    /// Counts the documents registered (see [`Entry::document`]).
    documents: u64,
    /// The windows that have a document now.
    windows: HashMap<WindowId, Entry>,
    top: Option<WindowId>,
    /// The engines of the page's documents, one for each origin (see [`lode_js::Agent`]).
    agents: Vec<(Origin, WeakAgent)>,
    queue: VecDeque<Work>,
    /// What the documents that run scripts give to those of their frames.
    nurseries: HashMap<WindowId, Rc<Nursery>>,
    /// Frame documents that scripts reached before the page took their frames in, by the parent
    /// window and the element there.
    early: HashMap<(WindowId, NodeId), Early>,
    /// Those whose frames are gone, until the tree is not borrowed any more: dropping one drops
    /// a handle.
    gone: Vec<Early>,
}

/// Ownership is absent while a capability travels in a queued message.
struct Port {
    owner: Option<WindowId>,
    peer: Option<u64>,
    name: Option<String>,
    started: bool,
}
struct FrameWindow {
    id: WindowId,
    /// Nothing has been loaded in the frame yet: it shows `about:blank`.
    blank: bool,
}
struct Entry {
    /// Which document of the window this is: a later one may take its place before the handle
    /// of the earlier is dropped.
    document: u64,
    parent: Option<WindowId>,
    /// The iframe element in the parent's document that shows this window.
    iframe: Option<NodeId>,
    origin: Origin,
    /// The document's URL as script reads it (`about:blank`, `about:srcdoc`).
    url: Url,
    /// The window's last activation timestamp (HTML "user activation"): `None` before the
    /// first activation (positive infinity) and after a consumption (negative infinity);
    /// `sticky` tells those two apart.
    activated_at: Option<Instant>,
    sticky: bool,
}

/// How long an activation stays transient (HTML "transient activation duration"). The same
/// five seconds the context-local fallback in `lode_js` uses.
pub(crate) const TRANSIENT_ACTIVATION: Duration = Duration::from_secs(5);

/// Something to deliver to a window's context.
pub(crate) enum Work {
    Message {
        target: WindowId,
        target_origin: TargetOrigin,
        sender: WindowId,
        sender_origin: Origin,
        data: Message,
    },
    /// The iframe navigation settled, possibly without a usable document.
    IframeLoad { parent: WindowId, iframe: NodeId },
}

/// A document's place in the tree as that of its window, for as long as it lives.
pub(crate) struct WindowHandle {
    tree: Tree,
    id: WindowId,
    document: u64,
}

impl WindowHandle {
    pub(crate) fn id(&self) -> WindowId {
        self.id
    }

    /// The document's URL changed (a fragment, `history.pushState()`).
    pub(crate) fn set_url(&self, url: &Url) {
        if let Some(entry) = self.tree.borrow_mut().windows.get_mut(&self.id)
            && entry.url != *url
        {
            entry.url = url.clone();
        }
    }

    /// The handle the window's script context gets.
    pub(crate) fn context(&self) -> Rc<dyn WindowsHost> {
        Rc::new(ContextWindows {
            tree: self.tree.clone(),
            own: self.id,
            document: self.document,
        })
    }

    /// The engine that the document shares with the page's others of its origin, which reach its
    /// objects. An opaque origin is same origin with nothing, not even a copy of itself: such a
    /// document has an engine of its own.
    pub(crate) fn agent(&self) -> Agent {
        let mut tree = self.tree.borrow_mut();
        let new = || Agent::new(&LoopLimits::default());
        let origin = match tree.windows.get(&self.id) {
            Some(entry) if !entry.origin.is_opaque() => entry.origin.clone(),
            _ => return new(),
        };
        tree.agents.retain(|(_, agent)| agent.upgrade().is_some());
        let mut agents = tree.agents.iter();
        let known =
            agents.find_map(|(o, agent)| o.same_origin(&origin).then(|| agent.upgrade()).flatten());
        known.unwrap_or_else(|| {
            let agent = new();
            tree.agents.push((origin, agent.downgrade()));
            agent
        })
    }

    /// Queues the `load` event of the iframe element that shows this window.
    pub(crate) fn iframe_loaded(&self) {
        let mut tree = self.tree.borrow_mut();
        let Some(Entry {
            parent: Some(parent),
            iframe: Some(iframe),
            ..
        }) = tree.windows.get(&self.id)
        else {
            return;
        };
        let (parent, iframe) = (*parent, *iframe);
        tree.iframe_settled(parent, iframe);
    }
}

impl WindowHandle {
    /// What the document gives to those of its frames. The page's scripts can then use a frame
    /// that they insert at once (see `frames::early`).
    pub(crate) fn set_nursery(&self, nursery: Nursery) {
        let mut tree = self.tree.borrow_mut();
        tree.nurseries.insert(self.id, Rc::new(nursery));
    }
}

impl Drop for WindowHandle {
    fn drop(&mut self) {
        {
            let mut tree = self.tree.borrow_mut();
            if tree.windows.get(&self.id).map(|e| e.document) != Some(self.document) {
                return;
            }
            tree.document_gone(self.id);
            if tree.top == Some(self.id) {
                tree.top = None;
            }
        }
        WindowTree::bury(&self.tree);
    }
}

impl WindowTree {
    pub(crate) fn new_tree() -> Tree {
        Rc::new(RefCell::new(WindowTree::default()))
    }

    /// Adds a window: the page's (`parent` is `None`, and it becomes the top), or a frame's,
    /// shown by `parent.1` in `parent.0`'s document.
    pub(crate) fn register(
        tree: &Tree,
        parent: Option<(WindowId, NodeId)>,
        (origin, url): (Origin, Url),
    ) -> WindowHandle {
        let mut t = tree.borrow_mut();
        let id = match parent {
            Some((parent, iframe)) => {
                let frame = t.frame_window(parent, iframe);
                frame.blank = false;
                let id = frame.id;
                t.document_gone(id);
                let early = t.early.remove(&(parent, iframe));
                t.gone.extend(early);
                id
            }
            None => {
                t.next += 1;
                t.next
            }
        };
        t.documents += 1;
        let document = t.documents;
        t.windows.insert(
            id,
            Entry {
                document,
                parent: parent.map(|p| p.0),
                iframe: parent.map(|p| p.1),
                origin,
                url,
                activated_at: None,
                sticky: false,
            },
        );
        if parent.is_none() {
            t.remote.clear();
            t.dialogs = 0;
            t.ports.clear();
            t.queue.clear();
            // Another page is another world, also one of the same origin.
            t.agents.clear();
            t.top = Some(id);
        }
        drop(t);
        WindowTree::bury(tree);
        WindowHandle {
            tree: tree.clone(),
            id,
            document,
        }
    }

    /// The window of the frame `iframe` in `parent`'s document.
    fn frame_window(&mut self, parent: WindowId, iframe: NodeId) -> &mut FrameWindow {
        let next = &mut self.next;
        self.frames.entry((parent, iframe)).or_insert_with(|| {
            *next += 1;
            FrameWindow {
                id: *next,
                blank: true,
            }
        })
    }

    /// The parent window and element of the frame whose window is `id`.
    fn frame_of(&self, id: WindowId) -> Option<(WindowId, NodeId)> {
        let mut frames = self.frames.iter();
        frames.find(|(_, f)| f.id == id).map(|(key, _)| *key)
    }

    /// Forgets the document of the window `id` and what belongs to it: its frames, its ports
    /// and what is on its way to it.
    fn document_gone(&mut self, id: WindowId) {
        self.windows.remove(&id);
        self.nurseries.remove(&id);
        self.frames.retain(|(parent, _), _| *parent != id);
        let early = self.early.extract_if(|(parent, _), _| *parent == id);
        self.gone.extend(early.map(|(_, early)| early));
        self.remote
            .retain(|target, (peer, _)| *target != id && *peer != id);
        self.ports.retain(|_, p| p.owner != Some(id));
        self.queue.retain(|w| match w {
            Work::Message { target, data, .. } => *target != id || data.route().is_some(),
            Work::IframeLoad { parent, .. } => *parent != id,
        });
    }

    /// Forgets the frames of `parent` whose elements are not in its document any more: the same
    /// element put back later shows another window.
    pub(crate) fn keep_frames(tree: &Tree, parent: WindowId, mut keep: impl FnMut(NodeId) -> bool) {
        {
            let tree = &mut *tree.borrow_mut();
            tree.frames.retain(|(p, n), _| *p != parent || keep(*n));
            let frames = &tree.frames;
            let early = tree.early.extract_if(|key, _| !frames.contains_key(key));
            tree.gone.extend(early.map(|(_, early)| early));
        }
        WindowTree::bury(tree);
    }

    /// Drops the documents that [`WindowTree::gone`] has.
    fn bury(tree: &Tree) {
        // The borrow ends before the documents do.
        let gone = std::mem::take(&mut tree.borrow_mut().gone);
        drop(gone);
    }

    /// Keeps the document that a script reached before the page took its frame in.
    pub(crate) fn keep_early(tree: &Tree, frame: (WindowId, NodeId), early: Early) {
        let before = tree.borrow_mut().early.insert(frame, early);
        debug_assert!(before.is_none(), "a frame shows one document");
    }

    /// What [`WindowTree::keep_early`] kept.
    pub(crate) fn take_early(tree: &Tree, frame: (WindowId, NodeId)) -> Option<Early> {
        tree.borrow_mut().early.remove(&frame)
    }

    /// The top-level window `id` belongs to, through its parents; `None` for a window that is
    /// gone or whose chain is broken (a frame of a document that was replaced).
    fn top_of(&self, mut id: WindowId) -> Option<WindowId> {
        // A chain is at most as long as the tree is large; guard against a cycle anyway.
        for _ in 0..=self.windows.len() {
            match self.windows.get(&id)?.parent {
                Some(parent) => id = parent,
                None => return (self.top == Some(id)).then_some(id),
            }
        }
        None
    }

    /// Whether `ancestor` is a proper ancestor of `id`.
    fn is_ancestor(&self, ancestor: WindowId, mut id: WindowId) -> bool {
        for _ in 0..=self.windows.len() {
            match self.windows.get(&id).and_then(|e| e.parent) {
                Some(parent) if parent == ancestor => return true,
                Some(parent) => id = parent,
                None => return false,
            }
        }
        false
    }

    /// HTML "activation notification" for a user gesture dispatched in the document of `id`
    /// at `now`: the window itself, every ancestor window (whatever its origin) and every
    /// descendant window whose origin is same origin with `id`'s get `now` as their last
    /// activation timestamp. An opaque origin is same origin with nothing here, not even a copy
    /// of itself (stricter than the standard, which lets an `about:srcdoc` child of an opaque
    /// document share its origin). A window that is gone or not in the current top-level
    /// window's tree activates nothing.
    pub(crate) fn notify_activation(&mut self, id: WindowId, now: Instant) {
        if self.top_of(id).is_none() {
            return;
        }
        let Some(origin) = self.windows.get(&id).map(|e| e.origin.clone()) else {
            return;
        };
        let mut chosen = vec![id];
        let mut up = id;
        while let Some(parent) = self.windows.get(&up).and_then(|e| e.parent) {
            if chosen.contains(&parent) {
                break;
            }
            chosen.push(parent);
            up = parent;
        }
        if !origin.is_opaque() {
            chosen.extend(
                self.windows
                    .iter()
                    .filter(|&(&w, e)| {
                        !e.origin.is_opaque()
                            && e.origin.same_origin(&origin)
                            && self.is_ancestor(id, w)
                    })
                    .map(|(&w, _)| w),
            );
        }
        for w in chosen {
            if let Some(e) = self.windows.get_mut(&w) {
                e.activated_at = Some(now);
                e.sticky = true;
            }
        }
    }

    /// Whether the window `id` has transient activation at `now`; a gone window has none.
    pub(crate) fn transient_activation(&self, id: WindowId, now: Instant) -> bool {
        self.windows
            .get(&id)
            .and_then(|e| e.activated_at)
            .is_some_and(|at| now.saturating_duration_since(at) < TRANSIENT_ACTIVATION)
    }

    /// Whether the window `id` has sticky activation (`hasBeenActive`).
    pub(crate) fn sticky_activation(&self, id: WindowId) -> bool {
        self.windows.get(&id).is_some_and(|e| e.sticky)
    }

    /// HTML "consume user activation" by an API that needs transient activation in `id`'s
    /// context: returns whether `id` had transient activation at `now`, and if it had, every
    /// window of its top-level window's tree (every origin) loses its transient activation and
    /// keeps its sticky activation. Without transient activation nothing changes.
    pub(crate) fn consume_activation(&mut self, id: WindowId, now: Instant) -> bool {
        if !self.transient_activation(id, now) {
            return false;
        }
        let Some(top) = self.top_of(id) else {
            // Not in the current tree: it had a stamp, but can consume only its own.
            if let Some(e) = self.windows.get_mut(&id) {
                e.activated_at = None;
            }
            return false;
        };
        let tree: Vec<WindowId> = self
            .windows
            .keys()
            .copied()
            .filter(|&w| self.top_of(w) == Some(top))
            .collect();
        for w in tree {
            if let Some(e) = self.windows.get_mut(&w) {
                e.activated_at = None;
            }
        }
        true
    }

    pub(crate) fn iframe_settled(&mut self, parent: WindowId, iframe: NodeId) {
        self.frame_window(parent, iframe).blank = false;
        self.push(Work::IframeLoad { parent, iframe });
    }

    fn push(&mut self, work: Work) {
        if self.queue.len() >= MAX_QUEUED {
            return;
        }
        if let Work::Message { data, .. } = &work {
            let queued = self.queue.iter().map(|w| match w {
                Work::Message { data, .. } => data.charge(),
                _ => 0,
            });
            if queued.sum::<usize>() + data.charge() > MAX_QUEUED_BYTES {
                return;
            }
        }
        self.queue.push_back(work);
    }

    pub(crate) fn has_work(&self) -> bool {
        self.queue.iter().any(|w| self.ready(w))
    }
    pub(crate) fn ready(&self, w: &Work) -> bool {
        if let Work::Message { data, .. } = w
            && let Some((id, _)) = data.route()
            && let Some(p) = self.ports.get(&id)
        {
            return p.started && p.owner.is_some();
        }
        true
    }

    /// Takes the work of one pump.
    pub(crate) fn take_work(&mut self) -> Vec<Work> {
        let mut work = vec![];
        for _ in 0..self.queue.len() {
            let Some(w) = self.queue.pop_front() else {
                break;
            };
            if work.len() < MAX_DELIVERED_PER_PUMP && self.ready(&w) {
                work.push(w)
            } else {
                self.queue.push_back(w)
            }
        }
        work
    }

    /// Puts back work whose target is not ready yet (its parsed scripts have not run).
    pub(crate) fn hold(&mut self, work: Vec<Work>) {
        for w in work.into_iter().rev() {
            if self.queue.len() < MAX_QUEUED {
                self.queue.push_front(w);
            }
        }
        // Reclaim transfers dropped on wrong targetOrigin, a gone context,
        // queue overflow, or delivery without a listener.
        let mut transit = std::collections::HashSet::new();
        for w in &self.queue {
            if let Work::Message { data, .. } = w {
                transit.extend(data.ports().iter().copied())
            }
        }
        self.ports
            .retain(|id, p| p.owner.is_some() || transit.contains(id));
    }
    fn detach(&mut self, source: WindowId, ids: &[u64]) -> bool {
        if !ids.iter().all(|id| {
            self.ports
                .get(id)
                .is_some_and(|p| p.owner == Some(source) && p.name.is_none())
        }) {
            return false;
        }
        for id in ids {
            if let Some(p) = self.ports.get_mut(id) {
                p.owner = None;
                p.started = false
            }
        }
        true
    }

    /// The `message` event for `work` if its target still exists and its origin matches.
    pub(crate) fn message_for(&self, work: &Work) -> Option<(WindowId, MessageEventInit)> {
        let Work::Message {
            target,
            target_origin,
            sender,
            sender_origin,
            data,
        } = work
        else {
            return None;
        };
        let target = match data.route() {
            Some((id, _)) => self.ports.get(&id)?.owner?,
            None => *target,
        };
        let entry = self.windows.get(&target)?;
        let allowed = match target_origin {
            TargetOrigin::Any => true,
            TargetOrigin::Sender => sender_origin.same_origin(&entry.origin),
            TargetOrigin::Url(url) => Origin::of(url).same_origin(&entry.origin),
        };
        allowed.then(|| {
            (
                target,
                MessageEventInit {
                    data: match sender_origin.same_origin(&entry.origin) {
                        true => data.clone(),
                        false => data.clone().for_other_origin(),
                    },
                    origin: if matches!(data.route(), Some((_, false))) {
                        String::new()
                    } else {
                        sender_origin.ascii_serialization()
                    },
                    source: data.route().is_none().then_some(*sender),
                },
            )
        })
    }
}

/// One context's view of the tree.
struct ContextWindows {
    tree: Tree,
    own: WindowId,
    /// See [`Entry::document`].
    document: u64,
}

type PermissionHandler = Rc<dyn Fn(&crate::ViewEvent) -> crate::WebDecision>;
impl crate::View {
    /// Install before loading. No handler means denial. The embedder should
    /// check the requesting origin and approve only the presented action.
    pub fn set_permission_handler(
        &mut self,
        handler: impl Fn(&crate::ViewEvent) -> crate::WebDecision + 'static,
    ) {
        self.windows.borrow_mut().permissions = Some(Rc::new(handler));
    }
}
impl WindowsHost for ContextWindows {
    fn secure_context(&self) -> bool {
        let t = self.tree.borrow();
        let mut id = self.own;
        // Include every ancestor, using the core's effective origin even for
        // inherited documents. Detached and opaque contexts fail closed.
        loop {
            let Some(w) = t.windows.get(&id) else {
                return false;
            };
            if w.origin.is_opaque()
                || !url::Url::parse(&w.origin.ascii_serialization())
                    .is_ok_and(|url| lode_net::policy::is_potentially_trustworthy(&url))
            {
                return false;
            }
            let Some(parent) = w.parent else {
                return t.top == Some(id);
            };
            id = parent;
        }
    }
    fn open_ports(&self, name: Option<String>) -> Option<(u64, u64)> {
        let mut t = self.tree.borrow_mut();
        let broadcast = name.is_some();
        let n = if broadcast { 1 } else { 2 };
        if name.as_ref().is_some_and(|s| s.len() > 1024)
            || t.ports.len() + n > 128
            || !t.windows.contains_key(&self.own)
        {
            return None;
        }
        let a = t.next_port.checked_add(1)?;
        let b = t.next_port.checked_add(n as u64)?;
        t.next_port = b;
        for id in a..=b {
            t.ports.insert(
                id,
                Port {
                    owner: Some(self.own),
                    started: broadcast,
                    peer: (!broadcast).then_some(if id == a { b } else { a }),
                    name: name.clone(),
                },
            );
        }
        Some((a, b))
    }
    fn close_port(&self, id: u64) {
        let mut t = self.tree.borrow_mut();
        if t.ports.get(&id).is_some_and(|p| p.owner == Some(self.own)) {
            t.ports.remove(&id);
        }
    }
    fn start_port(&self, id: u64) {
        if let Some(p) = self
            .tree
            .borrow_mut()
            .ports
            .get_mut(&id)
            .filter(|p| p.owner == Some(self.own))
        {
            p.started = true
        }
    }
    fn receive_ports(&self, ids: &[u64]) -> bool {
        let mut t = self.tree.borrow_mut();
        if !ids
            .iter()
            .all(|id| t.ports.get(id).is_some_and(|p| p.owner.is_none()))
        {
            return false;
        }
        for id in ids {
            if let Some(p) = t.ports.get_mut(id) {
                p.owner = Some(self.own)
            }
        }
        true
    }
    fn send_port(&self, id: u64, data: Message) {
        let mut t = self.tree.borrow_mut();
        let Some(p) = t.ports.get(&id).filter(|p| p.owner == Some(self.own)) else {
            return;
        };
        let Some(origin) = t.windows.get(&self.own).map(|w| w.origin.clone()) else {
            return;
        };
        let broadcast = p.name.is_some();
        let targets = if let Some(peer) = p.peer {
            vec![peer]
        } else {
            if origin.is_opaque() || !data.ports().is_empty() {
                return;
            }
            t.ports
                .iter()
                .filter_map(|(&k, q)| {
                    let receiver = t.windows.get(&q.owner?)?;
                    (k != id
                        && q.name == p.name
                        && !receiver.origin.is_opaque()
                        && origin.same_origin(&receiver.origin))
                    .then_some(k)
                })
                .collect()
        };
        if !t.detach(self.own, data.ports()) {
            return;
        }
        for to in targets {
            if !t.ports.contains_key(&to) || data.ports().contains(&to) {
                continue;
            }
            t.push(Work::Message {
                target: self.own,
                target_origin: if broadcast {
                    TargetOrigin::Sender
                } else {
                    TargetOrigin::Any
                },
                sender: self.own,
                sender_origin: origin.clone(),
                data: data.clone().to(to, broadcast),
            });
        }
    }
    fn has_permission_handler(&self) -> bool {
        let t = self.tree.borrow();
        t.permissions.is_some()
            && t.windows
                .get(&self.own)
                .is_some_and(|e| !e.origin.is_opaque())
    }
    fn permission(&self, request: crate::WebRequest, emit: &dyn Fn(String)) -> crate::WebDecision {
        let (origin, handler) = {
            let t = self.tree.borrow();
            let Some(entry) = t.windows.get(&self.own).filter(|e| !e.origin.is_opaque()) else {
                return crate::WebDecision::Deny;
            };
            (entry.origin.ascii_serialization(), t.permissions.clone())
        };
        let Some(handler) = handler else {
            return crate::WebDecision::Deny;
        };
        emit(origin.clone());
        handler(&crate::ViewEvent::WebPermission { origin, request })
    }
    fn notify_activation(&self) -> bool {
        self.tree
            .borrow_mut()
            .notify_activation(self.own, Instant::now());
        true
    }
    fn activation(&self) -> Option<(bool, bool)> {
        let t = self.tree.borrow();
        Some((
            t.transient_activation(self.own, Instant::now()),
            t.sticky_activation(self.own),
        ))
    }
    fn consume_activation(&self) -> Option<bool> {
        Some(
            self.tree
                .borrow_mut()
                .consume_activation(self.own, Instant::now()),
        )
    }
    fn reserve_dialog(&self) -> bool {
        let mut t = self.tree.borrow_mut();
        if t.dialogs >= 8 || !t.windows.contains_key(&self.own) {
            return false;
        }
        t.dialogs += 1;
        true
    }
    fn own(&self) -> WindowId {
        self.own
    }

    fn is_current(&self) -> bool {
        let tree = self.tree.borrow();
        (tree.windows.get(&self.own)).is_some_and(|entry| entry.document == self.document)
    }

    fn frame_element(&self) -> Option<NodeId> {
        self.tree.borrow().frame_of(self.own).map(|f| f.1)
    }

    fn parent_of(&self, id: WindowId) -> Option<WindowId> {
        self.tree.borrow().frame_of(id).map(|f| f.0)
    }

    fn top(&self) -> WindowId {
        self.tree.borrow().top.unwrap_or(self.own)
    }

    fn length_of(&self, id: WindowId) -> usize {
        let tree = self.tree.borrow();
        tree.frames.keys().filter(|(p, _)| *p == id).count()
    }

    fn closed(&self, id: WindowId) -> bool {
        let tree = self.tree.borrow();
        !tree.windows.contains_key(&id) && tree.frame_of(id).is_none()
    }

    fn content_window(&self, iframe: NodeId) -> Option<WindowId> {
        let mut tree = self.tree.borrow_mut();
        // The document of this context may be gone while its scripts still run.
        tree.windows.get(&self.own)?;
        Some(tree.frame_window(self.own, iframe).id)
    }

    fn url_of(&self, id: WindowId) -> Option<Url> {
        let tree = self.tree.borrow();
        let own = tree.windows.get(&self.own)?;
        let Some(other) = tree.windows.get(&id) else {
            // A frame that has not loaded anything, or one whose load failed: which of them the
            // page may only know as long as nothing came back.
            let blank = |f: &FrameWindow| f.id == id && f.blank;
            let blank = tree.frames.iter().any(|(k, f)| k.0 == self.own && blank(f));
            return blank.then(|| Url::parse("about:blank").expect("a constant"));
        };
        // As for activation: an opaque origin is same origin with nothing.
        (!own.origin.is_opaque() && own.origin.same_origin(&other.origin))
            .then(|| other.url.clone())
    }

    fn blank_frame(&self, iframe: NodeId, doc: &Document) -> Option<BlankFrame> {
        let nursery = {
            let mut tree = self.tree.borrow_mut();
            if tree.windows.get(&self.own)?.document != self.document {
                return None;
            }
            let id = {
                let frame = tree.frame_window(self.own, iframe);
                frame.blank.then_some(frame.id)?
            };
            if tree.windows.contains_key(&id) || !frames::early::fits(tree.nurseries.len()) {
                return None;
            }
            tree.nurseries.get(&self.own)?.clone()
        };
        nursery.blank(&self.tree, (self.own, iframe), doc)
    }

    fn frame_of(&self, id: WindowId) -> Option<NodeId> {
        let (parent, iframe) = self.tree.borrow().frame_of(id)?;
        (parent == self.own).then_some(iframe)
    }

    fn post(&self, target: WindowId, target_origin: TargetOrigin, data: Message) {
        let mut tree = self.tree.borrow_mut();
        let Some(sender_origin) = tree.windows.get(&self.own).map(|e| e.origin.clone()) else {
            return;
        };
        if !tree.detach(self.own, data.ports()) {
            return;
        }
        tree.push(Work::Message {
            target,
            target_origin,
            sender: self.own,
            sender_origin,
            data,
        });
    }
}

impl WindowTree {
    pub(crate) fn proxy(&mut self, proxy: WindowId, peer: WindowId) {
        self.remote.insert(proxy, (peer, Vec::new()));
    }
    /// Called only after message_for verified the actual target origin.
    pub(crate) fn forward_remote(&mut self, target: WindowId, init: &MessageEventInit) -> bool {
        let Some((peer, out)) = self.remote.get_mut(&target) else {
            return false;
        };
        if init.source == Some(*peer)
            && out.len() < 16
            && let Some(data) = init.data.to_remote()
            && out.iter().map(String::len).sum::<usize>() + data.len() <= 8192
        {
            out.push(data);
        }
        true
    }
    pub(crate) fn exchange(&mut self, proxy: WindowId, input: &[String]) -> Option<Vec<String>> {
        let (target, out) = self.remote.get_mut(&proxy)?;
        let target = *target;
        let output = std::mem::take(out);
        let origin = self.windows.get(&proxy)?.origin.clone();
        let mut left = 8192usize;
        for text in input.iter().take(16) {
            left = left.checked_sub(text.len())?;
            let data = Message::from_remote(text)?;
            self.push(Work::Message {
                target,
                target_origin: TargetOrigin::Any,
                sender: proxy,
                sender_origin: origin.clone(),
                data,
            });
        }
        Some(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(s: &str) -> Origin {
        Origin::of(&url::Url::parse(s).unwrap())
    }

    /// top (a) > [same (a) > deep (a)], [cross (b) > back (a), cross_child (b)], [sandboxed (opaque)]
    struct Fixture {
        tree: Tree,
        top: WindowHandle,
        same: WindowHandle,
        deep: WindowHandle,
        cross: WindowHandle,
        back: WindowHandle,
        cross_child: WindowHandle,
        sandboxed: WindowHandle,
    }

    fn at(origin: Origin) -> (Origin, Url) {
        (origin, Url::parse("about:blank").unwrap())
    }

    fn fixture() -> Fixture {
        let tree = WindowTree::new_tree();
        let a = origin("https://a.test/");
        let b = origin("https://b.test/");
        let top = WindowTree::register(&tree, None, at(a.clone()));
        let mut doc = lode_dom::Document::new();
        let nodes: Vec<_> = (0..4)
            .map(|_| doc.create_element("iframe", vec![]))
            .collect();
        let n = |i: usize| nodes[i];
        let same = WindowTree::register(&tree, Some((top.id(), n(1))), at(a.clone()));
        let deep = WindowTree::register(&tree, Some((same.id(), n(1))), at(a.clone()));
        let cross = WindowTree::register(&tree, Some((top.id(), n(2))), at(b.clone()));
        let back = WindowTree::register(&tree, Some((cross.id(), n(1))), at(a));
        let cross_child = WindowTree::register(&tree, Some((cross.id(), n(2))), at(b));
        let sandboxed = WindowTree::register(&tree, Some((top.id(), n(3))), at(Origin::opaque()));
        Fixture {
            tree,
            top,
            same,
            deep,
            cross,
            back,
            cross_child,
            sandboxed,
        }
    }

    impl Fixture {
        fn active(&self, now: Instant) -> Vec<bool> {
            let t = self.tree.borrow();
            [
                &self.top,
                &self.same,
                &self.deep,
                &self.cross,
                &self.back,
                &self.cross_child,
                &self.sandboxed,
            ]
            .iter()
            .map(|w| t.transient_activation(w.id(), now))
            .collect()
        }
    }

    #[test]
    fn a_frame_keeps_its_window_from_document_to_document() {
        let f = fixture();
        let top = f.top.context();
        let mut doc = lode_dom::Document::new();
        let nodes: Vec<_> = (0..9)
            .map(|_| doc.create_element("iframe", vec![]))
            .collect();
        let node = nodes[8];
        // Before anything is loaded the frame is there, blank and open.
        let id = top.content_window(node).expect("a window");
        assert_eq!(top.content_window(node), Some(id));
        assert!(!top.closed(id));
        assert_eq!(top.url_of(id).unwrap().as_str(), "about:blank");
        assert_eq!(
            (top.parent_of(id), top.frame_of(id)),
            (Some(f.top.id()), Some(node))
        );
        let message = || Message::from_remote("1").expect("a number");
        top.post(id, TargetOrigin::Any, message());
        assert!(f.tree.borrow().has_work());
        let b = || at(origin("https://b.test/"));
        let first = WindowTree::register(&f.tree, Some((f.top.id(), node)), b());
        assert_eq!(first.id(), id);
        // What was sent to the blank document does not reach the next one.
        assert!(!f.tree.borrow().has_work());
        assert_eq!(top.url_of(id), None);
        let inner = first.context().content_window(nodes[1]).unwrap();
        // The next document comes before the first one is dropped.
        let second = WindowTree::register(&f.tree, Some((f.top.id(), node)), b());
        assert_eq!(second.id(), id);
        drop(first);
        assert!(!top.closed(id) && top.closed(inner));
        top.post(id, TargetOrigin::Any, message());
        assert!(f.tree.borrow().has_work());
        drop(second);
        assert!(!f.tree.borrow().has_work());
        // A failed load reads as one of another origin.
        assert!(!top.closed(id) && top.url_of(id).is_none());
        // Taken out of the document the frame is gone, and another one when put back.
        WindowTree::keep_frames(&f.tree, f.top.id(), |n| n != node);
        assert!(top.closed(id));
        assert_ne!(top.content_window(node), Some(id));
    }

    #[test]
    fn a_gesture_activates_same_origin_descendants_only() {
        let f = fixture();
        let now = Instant::now();
        f.tree.borrow_mut().notify_activation(f.top.id(), now);
        // The same-origin grandchild under a cross-origin child is activated (the standard
        // filters each descendant by origin); the cross-origin and opaque children are not.
        assert_eq!(f.active(now), [true, true, true, false, true, false, false]);
    }

    #[test]
    fn a_gesture_in_a_frame_activates_its_ancestors_and_not_its_siblings() {
        let f = fixture();
        let now = Instant::now();
        f.tree.borrow_mut().notify_activation(f.back.id(), now);
        assert_eq!(
            f.active(now),
            [true, false, false, true, true, false, false]
        );
        let f = fixture();
        f.tree.borrow_mut().notify_activation(f.cross.id(), now);
        assert_eq!(
            f.active(now),
            [true, false, false, true, false, true, false]
        );
        let f = fixture();
        f.tree.borrow_mut().notify_activation(f.sandboxed.id(), now);
        assert_eq!(
            f.active(now),
            [true, false, false, false, false, false, true]
        );
    }

    #[test]
    fn an_opaque_origin_is_same_origin_with_nothing_even_a_copy_of_itself() {
        let tree = WindowTree::new_tree();
        let o = Origin::opaque();
        let top = WindowTree::register(&tree, None, at(o.clone()));
        let iframe = lode_dom::Document::new().root();
        let child = WindowTree::register(&tree, Some((top.id(), iframe)), at(o));
        let now = Instant::now();
        tree.borrow_mut().notify_activation(top.id(), now);
        assert!(tree.borrow().transient_activation(top.id(), now));
        assert!(!tree.borrow().transient_activation(child.id(), now));
    }

    #[test]
    fn consumption_in_one_window_consumes_in_the_whole_tree_and_keeps_sticky() {
        let f = fixture();
        let now = Instant::now();
        f.tree.borrow_mut().notify_activation(f.top.id(), now);
        f.tree
            .borrow_mut()
            .notify_activation(f.cross_child.id(), now);
        assert_eq!(f.active(now), [true, true, true, true, true, true, false]);
        // A cross-origin frame's API consumes the activation of the whole tree.
        assert!(
            f.tree
                .borrow_mut()
                .consume_activation(f.cross_child.id(), now)
        );
        assert_eq!(f.active(now), [false; 7]);
        let t = f.tree.borrow();
        for w in [&f.top, &f.same, &f.deep, &f.cross, &f.back, &f.cross_child] {
            assert!(t.sticky_activation(w.id()));
        }
        assert!(!t.sticky_activation(f.sandboxed.id()));
        drop(t);
        // Only once.
        assert!(!f.tree.borrow_mut().consume_activation(f.top.id(), now));
        // A window without transient activation consumes nothing of the others.
        let f = fixture();
        f.tree.borrow_mut().notify_activation(f.cross.id(), now);
        assert!(!f.tree.borrow_mut().consume_activation(f.same.id(), now));
        assert!(f.tree.borrow().transient_activation(f.top.id(), now));
    }

    #[test]
    fn transient_activation_expires_after_five_seconds() {
        let f = fixture();
        let now = Instant::now();
        f.tree.borrow_mut().notify_activation(f.top.id(), now);
        let later = now + TRANSIENT_ACTIVATION - Duration::from_millis(1);
        assert!(f.tree.borrow().transient_activation(f.same.id(), later));
        let expired = now + TRANSIENT_ACTIVATION;
        assert!(!f.tree.borrow().transient_activation(f.same.id(), expired));
        assert!(!f.tree.borrow().transient_activation(f.top.id(), expired));
        assert!(!f.tree.borrow_mut().consume_activation(f.top.id(), expired));
        assert!(f.tree.borrow().sticky_activation(f.same.id()));
    }

    #[test]
    fn a_gone_window_and_a_stale_tree_activate_nothing() {
        let f = fixture();
        let now = Instant::now();
        let gone = f.deep.id();
        drop(f.deep);
        f.tree.borrow_mut().notify_activation(gone, now);
        assert!(!f.tree.borrow().transient_activation(f.top.id(), now));
        // A new page replaces the top: the old page's frames are no longer in its tree.
        let new_top = WindowTree::register(&f.tree, None, at(origin("https://a.test/")));
        f.tree.borrow_mut().notify_activation(f.same.id(), now);
        assert!(!f.tree.borrow().transient_activation(f.same.id(), now));
        f.tree.borrow_mut().notify_activation(new_top.id(), now);
        assert!(!f.tree.borrow().transient_activation(f.top.id(), now));
    }
}
