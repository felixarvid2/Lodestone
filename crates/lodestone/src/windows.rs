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
    permissions: Option<PermissionHandler>,
    next: WindowId,
    windows: HashMap<WindowId, Entry>,
    top: Option<WindowId>,
    queue: VecDeque<Work>,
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
        !self.queue.is_empty()
    }

    /// Takes the work of one pump.
    pub(crate) fn take_work(&mut self) -> Vec<Work> {
        let n = self.queue.len().min(MAX_DELIVERED_PER_PUMP);
        self.queue.drain(..n).collect()
    }

    /// Puts back work whose target is not ready yet (its parsed scripts have not run).
    pub(crate) fn hold(&mut self, work: Vec<Work>) {
        for w in work.into_iter().rev() {
            if self.queue.len() < MAX_QUEUED {
                self.queue.push_front(w);
            }
        }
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
        let entry = self.windows.get(target)?;
        let allowed = match target_origin {
            TargetOrigin::Any => true,
            TargetOrigin::Sender => sender_origin.same_origin(&entry.origin),
            TargetOrigin::Url(url) => Origin::of(url).same_origin(&entry.origin),
        };
        allowed.then(|| {
            (
                *target,
                MessageEventInit {
                    data: data.clone(),
                    origin: sender_origin.ascii_serialization(),
                    source: Some(*sender),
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
        tree.push(Work::Message {
            target,
            target_origin,
            sender: self.own,
            sender_origin,
            data,
        });
    }
}
