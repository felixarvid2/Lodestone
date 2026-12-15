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

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};

use lode_dom::NodeId;
use lode_js::dom::windows::{Message, MessageEventInit, TargetOrigin, WindowId, WindowsHost};
use lode_net::Origin;

/// Messages (and iframe `load` events) that can wait for delivery; more are dropped.
pub(crate) const MAX_QUEUED: usize = 256;

/// Messages delivered in one pump; the rest wait for the next.
pub(crate) const MAX_DELIVERED_PER_PUMP: usize = 64;

/// The window tree of a view, shared by the view and every script context in it.
pub(crate) type Tree = Rc<RefCell<WindowTree>>;

#[derive(Default)]
pub(crate) struct WindowTree {
    dialogs: u8,
    next_port: u64,
    ports: HashMap<u64, Port>,
    permissions: Option<PermissionHandler>,
    next: WindowId,
    windows: HashMap<WindowId, Entry>,
    top: Option<WindowId>,
    queue: VecDeque<Work>,
}

/// Ownership is absent while a capability travels in a queued message.
struct Port {
    owner: Option<WindowId>,
    peer: Option<u64>,
    name: Option<String>,
    started: bool,
}
struct Entry {
    parent: Option<WindowId>,
    /// The iframe element in the parent's document that shows this window.
    iframe: Option<NodeId>,
    origin: Origin,
}

/// Something to deliver to a window's context.
pub(crate) enum Work {
    Message {
        target: WindowId,
        target_origin: TargetOrigin,
        sender: WindowId,
        sender_origin: Origin,
        data: Message,
    },
    /// The frame document shown by `iframe` (an element of `parent`'s document) loaded.
    IframeLoad { parent: WindowId, iframe: NodeId },
}

/// A window's place in the tree, for as long as its document lives.
pub(crate) struct WindowHandle {
    tree: Tree,
    id: WindowId,
}

impl WindowHandle {
    pub(crate) fn id(&self) -> WindowId {
        self.id
    }

    /// The handle the window's script context gets.
    pub(crate) fn context(&self) -> Rc<dyn WindowsHost> {
        Rc::new(ContextWindows {
            tree: self.tree.clone(),
            own: self.id,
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
        let work = Work::IframeLoad {
            parent: *parent,
            iframe: *iframe,
        };
        tree.push(work);
    }
}

impl Drop for WindowHandle {
    fn drop(&mut self) {
        let mut tree = self.tree.borrow_mut();
        tree.windows.remove(&self.id);
        tree.ports.retain(|_, p| p.owner != Some(self.id));
        if tree.top == Some(self.id) {
            tree.top = None;
        }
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
        origin: Origin,
    ) -> WindowHandle {
        let mut t = tree.borrow_mut();
        t.next += 1;
        let id = t.next;
        t.windows.insert(
            id,
            Entry {
                parent: parent.map(|p| p.0),
                iframe: parent.map(|p| p.1),
                origin,
            },
        );
        if parent.is_none() {
            t.dialogs = 0;
            t.ports.clear();
            t.queue.clear();
            t.top = Some(id);
        }
        WindowHandle {
            tree: tree.clone(),
            id,
        }
    }

    fn push(&mut self, work: Work) {
        if self.queue.len() < MAX_QUEUED {
            self.queue.push_back(work);
        }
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
                    data: data.clone(),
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

    fn parent_of(&self, id: WindowId) -> Option<WindowId> {
        self.tree.borrow().windows.get(&id)?.parent
    }

    fn top(&self) -> WindowId {
        self.tree.borrow().top.unwrap_or(self.own)
    }

    fn length_of(&self, id: WindowId) -> usize {
        self.tree
            .borrow()
            .windows
            .values()
            .filter(|e| e.parent == Some(id))
            .count()
    }

    fn closed(&self, id: WindowId) -> bool {
        !self.tree.borrow().windows.contains_key(&id)
    }

    fn content_window(&self, iframe: NodeId) -> Option<WindowId> {
        self.tree
            .borrow()
            .windows
            .iter()
            .find(|(_, e)| e.parent == Some(self.own) && e.iframe == Some(iframe))
            .map(|(id, _)| *id)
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
