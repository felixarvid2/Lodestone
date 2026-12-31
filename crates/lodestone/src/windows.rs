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
    rc::{Rc, Weak},
    sync::Arc,
    time::{Duration, Instant},
};

use lode_dom::{Document, NodeId};
use lode_js::dom::{
    storage::{Area, StorageNews},
    windows::{BlankFrame, Message, MessageEventInit, TargetOrigin, WindowId, WindowsHost},
};
use lode_js::{Agent, LoopLimits, WeakAgent};
use lode_net::{Origin, ReferrerPolicy};
use url::Url;

use crate::frames::{
    self,
    early::{Early, Nursery},
};
use crate::storage::PageStorage;

/// Messages (and iframe `load` events) that can wait for delivery; more are dropped.
pub(crate) const MAX_QUEUED: usize = 4096;
/// Messages, and bytes of them, that one exchange with a frame in another process carries
/// (`lode_ipc::MAX_MAIL` and `MAX_MAIL_BYTES`).
const MAX_MAIL: usize = 256;
const MAX_MAIL_BYTES: usize = 4 << 20;
/// Messages, and bytes of them, that wait for a frame in another process. More are dropped.
const MAX_WAITING: usize = 1024;
const MAX_WAITING_BYTES: usize = 8 << 20;

/// Ports that one proxy holds for the page on its other side. A message with more is dropped.
const MAX_LINKS: usize = 32;
/// Ports of all the windows together.
const MAX_PORTS: usize = 128;

/// The most that the queued messages may charge together.
const MAX_QUEUED_BYTES: usize = 64 << 20;

/// Messages delivered in one pump; the rest wait for the next.
pub(crate) const MAX_DELIVERED_PER_PUMP: usize = 64;

/// The most ancestor origins `location.ancestorOrigins` lists (nearest first); the same cap as
/// `lode_js::dom::navigation::MAX_ANCESTOR_ORIGINS`. Further ancestors are not kept.
const MAX_ANCESTOR_ORIGINS: usize = 256;

/// The most permission decisions a view records (see [`crate::View::permission_decisions`]);
/// older ones are dropped first.
pub const MAX_PERMISSION_DECISIONS: usize = 256;
/// The most bytes of origin and request data the decision record holds together. Older
/// records are dropped first; one larger request is still recorded alone.
pub const MAX_PERMISSION_DECISION_BYTES: usize = 1 << 20;

/// The window tree of a view, shared by the view and every script context in it.
pub(crate) type Tree = Rc<RefCell<WindowTree>>;

#[derive(Default)]
pub(crate) struct WindowTree {
    // Target proxy -> its one local peer and a bounded outbox.
    remote: HashMap<WindowId, (WindowId, Vec<String>)>,
    /// The ports that a proxy holds for the page on its other side, by that proxy and the name
    /// they have on the way there.
    links: HashMap<(WindowId, PortName), u64>,
    dialogs: u8,
    next_port: u64,
    ports: HashMap<u64, Port>,
    permissions: Option<PermissionHandler>,
    /// The embedder's delegate, shared with the view: answers permission requests.
    delegate: Option<Rc<dyn crate::EmbedderDelegate>>,
    /// Bounded record of the delegate's permission decisions, oldest first.
    permission_log: PermissionLog,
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
    /// What the scripts of the parent document made of that `about:blank`.
    written: Option<Written>,
}

/// The markup that scripts gave a blank frame (see `lode_js::dom::windows::blank`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Written {
    pub(crate) text: Arc<str>,
    /// How many times the document was opened: each makes a `load` event of its own.
    pub(crate) opened: u32,
    /// How many such documents the frame has been given.
    count: u32,
}

/// Documents that scripts can give one blank frame. Later changes are not shown.
const MAX_WRITTEN_DOCUMENTS: u32 = 64;

/// The scripts in `html`, the start tags with what follows up to the end tag.
fn script_texts(html: &str) -> impl Iterator<Item = &str> {
    html.split("<script")
        .skip(1)
        .map(|s| s.split("</script").next().unwrap_or(s))
}
struct Entry {
    /// Which document of the window this is: a later one may take its place before the handle
    /// of the earlier is dropped.
    document: u64,
    parent: Option<WindowId>,
    /// The iframe element in the parent's document that shows this window.
    iframe: Option<NodeId>,
    origin: Origin,
    /// The document's internal ancestor origin objects list: the serialized form of these is what
    /// `location.ancestorOrigins` returns for this document, nearest first. Computed once when
    /// the document is created (HTML, "internal ancestor origin objects list creation steps"),
    /// masked by the iframe element's referrer policy, so later navigations of an ancestor do not
    /// change it.
    ancestor_origins: Vec<Origin>,
    /// The document's URL as script reads it (`about:blank`, `about:srcdoc`).
    url: Url,
    /// The window's last activation timestamp (HTML "user activation"): `None` before the
    /// first activation (positive infinity) and after a consumption (negative infinity);
    /// `sticky` tells those two apart.
    activated_at: Option<Instant>,
    sticky: bool,
    /// The user has put the focus in this document, with a press or Tab.
    entered: bool,
    /// Its web storage: the other documents that share it hear of its changes.
    storage: Weak<PageStorage>,
    /// The `iframe`s of its tree in tree order, with their names, as of its last update.
    frames: Vec<(NodeId, Box<str>)>,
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
    /// Another document changed the storage of the window `target`.
    Storage {
        target: WindowId,
        news: Rc<StorageNews>,
    },
}

impl Work {
    /// Whether it is a message to `window` itself, not to a port.
    fn is_mail_for(&self, window: WindowId) -> bool {
        matches!(self, Work::Message { target, data, .. }
            if *target == window && data.route().is_none())
    }
}

/// The name of a port on the way between two processes: the number that the process gave it that
/// sent it over, and whether that is this one.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PortName {
    ours: bool,
    number: u64,
}
impl PortName {
    /// `o7` for a port of the sender of the text, `y7` for one of its reader.
    fn text(self) -> String {
        format!("{}{}", if self.ours { 'o' } else { 'y' }, self.number)
    }
    /// As the reader of the text sees it.
    fn read(text: &str) -> Option<Self> {
        let (ours, number) = match text.strip_prefix('y') {
            Some(number) => (true, number),
            None => (false, text.strip_prefix('o')?),
        };
        let plain = number.bytes().all(|b| b.is_ascii_digit());
        let number = number.parse().ok().filter(|_| plain)?;
        Some(PortName { ours, number })
    }
}

/// One line of mail between two processes. A plain message is the text of its data alone, which
/// starts with `{`. `@to:3,4 {…}` is for the port `to` (none: for the window) and brings the
/// sender's ports 3 and 4 along. `!o7` says that nobody listens at that port any more.
enum Line<'a> {
    Message {
        to: Option<PortName>,
        ports: Vec<u64>,
        data: &'a str,
    },
    Closed(PortName),
}
impl<'a> Line<'a> {
    fn read(text: &'a str) -> Option<Self> {
        if let Some(name) = text.strip_prefix('!') {
            return PortName::read(name).map(Line::Closed);
        }
        let Some(rest) = text.strip_prefix('@') else {
            return Some(Line::Message {
                to: None,
                ports: vec![],
                data: text,
            });
        };
        let (head, data) = rest.split_once(' ')?;
        let (to, ports) = head.split_once(':')?;
        let to = match to {
            "" => None,
            name => Some(PortName::read(name)?),
        };
        let ports = (ports.split(',').filter(|p| !p.is_empty()))
            .map(|p| p.parse().ok())
            .collect::<Option<Vec<u64>>>()?;
        Some(Line::Message { to, ports, data })
    }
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

    /// Whether an `iframe` of the document is to get its `load` event.
    pub(crate) fn awaits_iframe_load(&self) -> bool {
        let tree = self.tree.borrow();
        let mut queue = tree.queue.iter();
        queue.any(|w| matches!(w, Work::IframeLoad { parent, .. } if *parent == self.id))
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
    /// See [`WindowTree::set_storage`].
    pub(crate) fn set_storage(&self, storage: &Rc<PageStorage>) {
        WindowTree::set_storage(&self.tree, self.id, storage);
    }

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
    pub(crate) fn new_tree(delegate: Rc<dyn crate::EmbedderDelegate>) -> Tree {
        Rc::new(RefCell::new(WindowTree {
            delegate: Some(delegate),
            ..WindowTree::default()
        }))
    }

    /// The permission decisions recorded so far, oldest first.
    pub(crate) fn permission_decisions(&self) -> Vec<crate::PermissionDecisionRecord> {
        self.permission_log.records.iter().cloned().collect()
    }

    /// Records one permission decision of the delegate.
    fn record_permission(
        &mut self,
        origin: &str,
        request: &crate::WebRequest,
        decision: crate::PermissionDecision,
    ) {
        self.permission_log.push(origin, request, decision);
    }

    /// Adds a window: the page's (`parent` is `None`, and it becomes the top), or a frame's,
    /// shown by `parent.1` in `parent.0`'s document. `referrer_policy` is the iframe element's
    /// referrer policy ([`crate::referrer::iframe_element_policy`]), used to mask
    /// `location.ancestorOrigins` for the new document; [`ReferrerPolicy::Default`] when there is
    /// no iframe container.
    pub(crate) fn register(
        tree: &Tree,
        parent: Option<(WindowId, NodeId)>,
        referrer_policy: ReferrerPolicy,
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
        // HTML "internal ancestor origin objects list creation steps": the list is a snapshot
        // taken now, from the parent document's list and the iframe element's referrer policy.
        let ancestor_origins = match parent {
            Some((parent, _)) => t.ancestor_origins_for(parent, &origin, referrer_policy),
            None => Vec::new(),
        };
        t.windows.insert(
            id,
            Entry {
                document,
                parent: parent.map(|p| p.0),
                iframe: parent.map(|p| p.1),
                origin,
                ancestor_origins,
                url,
                activated_at: None,
                sticky: false,
                entered: false,
                storage: Weak::new(),
                frames: Vec::new(),
            },
        );
        if parent.is_none() {
            t.remote.clear();
            t.dialogs = 0;
            t.ports.clear();
            t.links.clear();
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

    /// HTML "internal ancestor origin objects list creation steps" for a new document of
    /// `origin` in the frame of `parent`: the parent's origin first, then the parent's own stored
    /// list, nearest first. `no-referrer` masks the parent and every further ancestor same origin
    /// with the parent; `same-origin` does the same when the parent and the new document are
    /// cross-origin (the iframe element's `referrerpolicy` state). The result keeps at most
    /// [`MAX_ANCESTOR_ORIGINS`] origins.
    fn ancestor_origins_for(
        &self,
        parent: WindowId,
        origin: &Origin,
        referrer_policy: ReferrerPolicy,
    ) -> Vec<Origin> {
        let Some(parent_entry) = self.windows.get(&parent) else {
            return Vec::new();
        };
        let mut masked = match referrer_policy {
            ReferrerPolicy::NoReferrer => true,
            ReferrerPolicy::SameOrigin => !parent_entry.origin.same_origin(origin),
            _ => false,
        };
        let mut list =
            Vec::with_capacity((parent_entry.ancestor_origins.len() + 1).min(MAX_ANCESTOR_ORIGINS));
        if masked {
            list.push(Origin::opaque());
        } else {
            list.push(parent_entry.origin.clone());
        }
        for ancestor in &parent_entry.ancestor_origins {
            if list.len() >= MAX_ANCESTOR_ORIGINS {
                break;
            }
            if masked && ancestor.same_origin(&parent_entry.origin) {
                list.push(Origin::opaque());
                continue;
            }
            list.push(ancestor.clone());
            masked = false;
        }
        list
    }

    /// The window of the frame `iframe` in `parent`'s document.
    fn frame_window(&mut self, parent: WindowId, iframe: NodeId) -> &mut FrameWindow {
        let next = &mut self.next;
        self.frames.entry((parent, iframe)).or_insert_with(|| {
            *next += 1;
            FrameWindow {
                id: *next,
                blank: true,
                written: None,
            }
        })
    }

    /// The scripts of the window `parent` changed the document of its blank frame `iframe`.
    /// Returns whether the frame loads it. Scripts in there that have run are not run again
    /// because something beside them changed.
    pub(crate) fn write(
        &mut self,
        parent: WindowId,
        iframe: NodeId,
        text: String,
        opened: u32,
    ) -> bool {
        let written = &mut self.frame_window(parent, iframe).written;
        let count = written.as_ref().map_or(0, |w| w.count);
        let ran = written.as_ref().is_some_and(|w| {
            w.opened == opened
                && w.text.contains("<script")
                && script_texts(&w.text).eq(script_texts(&text))
        });
        if ran || count >= MAX_WRITTEN_DOCUMENTS {
            return false;
        }
        *written = Some(Written {
            text: text.into(),
            opened,
            count: count + 1,
        });
        true
    }

    /// What the scripts of `parent` gave its blank frame `iframe`.
    pub(crate) fn written(&self, parent: WindowId, iframe: NodeId) -> Option<Written> {
        self.frames.get(&(parent, iframe))?.written.clone()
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
        self.links.retain(|(proxy, _), _| *proxy != id);
        self.queue.retain(|w| match w {
            Work::Message { target, data, .. } => *target != id || data.route().is_some(),
            Work::IframeLoad { parent, .. } => *parent != id,
            Work::Storage { target, .. } => *target != id,
        });
    }

    /// Notes the frames that `parent` has now, those in shadow trees apart.
    pub(crate) fn note_frames(tree: &Tree, parent: WindowId, frames: Vec<(NodeId, Box<str>)>) {
        let tree = &mut *tree.borrow_mut();
        for (iframe, _) in &frames {
            tree.frame_window(parent, *iframe);
        }
        if let Some(entry) = tree.windows.get_mut(&parent) {
            entry.frames = frames;
        }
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

    /// Before the next layout, a script can insert and remove many blank
    /// frames. Only inspect the caller's early windows, a set bounded by
    /// the scripted-frame limit. Keep other documents' node IDs separate.
    fn discard_detached_blanks(&mut self, owner: WindowId, doc: &Document) -> bool {
        let before = self.gone.len();
        let stale = self.early.extract_if(|&(parent, node), _| {
            parent == owner && (!doc.contains(node) || !doc.is_inclusive_ancestor(doc.root(), node))
        });
        for (key, early) in stale {
            self.frames.remove(&key);
            self.gone.push(early);
        }
        self.gone.len() != before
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

    pub(crate) fn enter(&mut self, id: WindowId) {
        if let Some(e) = self.windows.get_mut(&id) {
            e.entered = true;
        }
    }

    /// Whether the user went into the document of `id` and did something there: a key that lands
    /// in it because its script took the focus is not that.
    pub(crate) fn used(&self, id: WindowId) -> bool {
        (self.windows.get(&id)).is_some_and(|e| e.entered && e.sticky)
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

    /// The document of the window `id` has `storage`.
    pub(crate) fn set_storage(tree: &Tree, id: WindowId, storage: &Rc<PageStorage>) {
        if let Some(entry) = tree.borrow_mut().windows.get_mut(&id) {
            entry.storage = Rc::downgrade(storage);
            storage.shown_in(tree, id);
        }
    }

    /// The windows other than `own` whose documents share the storage `area` of `storage`.
    pub(crate) fn sharing(
        &self,
        own: WindowId,
        storage: &PageStorage,
        area: Area,
    ) -> Vec<WindowId> {
        let shares = |e: &Entry| (e.storage.upgrade()).is_some_and(|s| s.shares(storage, area));
        (self.windows.iter())
            .filter(|&(&id, e)| id != own && shares(e))
            .map(|(&id, _)| id)
            .collect()
    }

    /// Queues the `storage` events of a change by the document of the window `own`.
    pub(crate) fn storage_changed(
        &mut self,
        own: WindowId,
        mut targets: Vec<WindowId>,
        mut news: StorageNews,
    ) {
        if let Some(entry) = self.windows.get(&own) {
            news.url = entry.url.to_string();
        }
        targets.sort_unstable();
        let news = Rc::new(news);
        for target in targets {
            self.push(Work::Storage {
                target,
                news: news.clone(),
            });
        }
    }

    pub(crate) fn iframe_settled(&mut self, parent: WindowId, iframe: NodeId) {
        self.frame_window(parent, iframe).blank = false;
        self.push(Work::IframeLoad { parent, iframe });
    }

    fn push(&mut self, work: Work) {
        if self.queue.len() >= MAX_QUEUED {
            return;
        }
        let charge = |w: &Work| match w {
            Work::Message { data, .. } => data.charge(),
            Work::Storage { news, .. } => {
                let size = |t: &Option<Vec<u16>>| t.as_ref().map_or(0, |t| t.len() * 2);
                size(&news.key) + size(&news.old) + size(&news.new)
            }
            Work::IframeLoad { .. } => 0,
        };
        let new = charge(&work);
        if new > 0 && self.queue.iter().map(charge).sum::<usize>() + new > MAX_QUEUED_BYTES {
            return;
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

    /// Takes work that is ready, so many of it.
    pub(crate) fn take_work(&mut self, most: usize) -> Vec<Work> {
        let mut work = vec![];
        for _ in 0..self.queue.len() {
            let Some(w) = self.queue.pop_front() else {
                break;
            };
            if work.len() < most && self.ready(&w) {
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

/// The view's bounded record of permission decisions: at most [`MAX_PERMISSION_DECISIONS`]
/// entries and [`MAX_PERMISSION_DECISION_BYTES`] bytes of origin and request data (the newest
/// replace the oldest; the last entry fits even if it alone exceeds the byte budget).
#[derive(Default)]
struct PermissionLog {
    records: VecDeque<crate::PermissionDecisionRecord>,
    bytes: usize,
}

/// Roughly how many bytes one record keeps alive (the fixed overhead plus the request's data).
fn request_bytes(request: &crate::WebRequest) -> usize {
    let payload = match request {
        crate::WebRequest::Query(s) | crate::WebRequest::AriaNotify { text: s, .. } => s.len(),
        crate::WebRequest::Speak {
            text, lang, voice, ..
        } => text.len() + lang.len() + voice.len(),
        crate::WebRequest::WriteClipboard(s) => s.len(),
        crate::WebRequest::WriteClipboardPng(bytes) => bytes.len(),
        crate::WebRequest::ShowNotification {
            title, body, tag, ..
        } => title.len() + body.len() + tag.len(),
        crate::WebRequest::CanShare { title, text, url }
        | crate::WebRequest::Share { title, text, url } => title.len() + text.len() + url.len(),
        crate::WebRequest::Vibrate(steps) => steps.len() * std::mem::size_of::<u32>(),
        crate::WebRequest::Picker { kind, accept, .. } => kind.len() + accept.len(),
        _ => 0,
    };
    payload + 128
}

impl PermissionLog {
    fn push(
        &mut self,
        origin: &str,
        request: &crate::WebRequest,
        decision: crate::PermissionDecision,
    ) {
        let cost = origin.len() + request_bytes(request);
        while !self.records.is_empty()
            && (self.records.len() >= MAX_PERMISSION_DECISIONS
                || self.bytes.saturating_add(cost) > MAX_PERMISSION_DECISION_BYTES)
        {
            if let Some(old) = self.records.pop_front() {
                self.bytes = self
                    .bytes
                    .saturating_sub(old.origin.len() + request_bytes(&old.request));
            }
        }
        self.bytes = self.bytes.saturating_add(cost);
        self.records.push_back(crate::PermissionDecisionRecord {
            origin: origin.to_owned(),
            request: request.clone(),
            decision,
        });
    }
}

impl crate::View {
    /// Install before loading. The embedder should check the requesting origin and approve only
    /// the presented action.
    ///
    /// The delegate's [`crate::EmbedderDelegate::permission_request`] answers first (it denies
    /// by default, so [`crate::AllowAll`] alone denies every permission): a `Deny` refuses the
    /// request without using this handler's answer, while `Allow` lets the handler supply the
    /// detailed decision. Without a handler an `Allow` grants the request. The handler still
    /// sees every request of a non-opaque origin as a [`crate::ViewEvent::WebPermission`]
    /// event.
    pub fn set_permission_handler(
        &mut self,
        handler: impl Fn(&crate::ViewEvent) -> crate::WebDecision + 'static,
    ) {
        self.windows.borrow_mut().permissions = Some(Rc::new(handler));
    }

    /// The permission decisions the delegate made so far, oldest first: at most
    /// [`crate::MAX_PERMISSION_DECISIONS`] records and about
    /// [`crate::MAX_PERMISSION_DECISION_BYTES`] bytes of origin and request data, the oldest
    /// dropped first. Requests from opaque origins are refused without asking and are not
    /// recorded.
    pub fn permission_decisions(&self) -> Vec<crate::PermissionDecisionRecord> {
        self.windows.borrow().permission_decisions()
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
            || t.ports.len() + n > MAX_PORTS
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
        let (origin, handler, delegate) = {
            let t = self.tree.borrow();
            let Some(entry) = t.windows.get(&self.own).filter(|e| !e.origin.is_opaque()) else {
                return crate::WebDecision::Deny;
            };
            (
                entry.origin.ascii_serialization(),
                t.permissions.clone(),
                t.delegate.clone(),
            )
        };
        // The delegate answers first, before the page's script or the handler sees anything.
        let decision = match &delegate {
            Some(delegate) => delegate.permission_request(&origin, &request),
            None => crate::PermissionDecision::Deny,
        };
        self.tree
            .borrow_mut()
            .record_permission(&origin, &request, decision);
        let allow = decision == crate::PermissionDecision::Allow;
        let Some(handler) = handler else {
            return if allow {
                crate::WebDecision::Grant
            } else {
                crate::WebDecision::Deny
            };
        };
        // The event stream stays: with a handler installed every request of a non-opaque
        // origin is presented to it and queued for the embedder.
        emit(origin.clone());
        let answer = handler(&crate::ViewEvent::WebPermission { origin, request });
        // A denied `beforeunload` permission means no prompt, so the document may leave (only
        // `Cancel` from an allowed handler keeps it); every other refusal is `Deny`.
        if allow {
            answer
        } else {
            crate::WebDecision::Deny
        }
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

    fn ancestor_origins(&self) -> Vec<String> {
        let tree = self.tree.borrow();
        let Some(entry) = tree
            .windows
            .get(&self.own)
            .filter(|entry| entry.document == self.document)
        else {
            return Vec::new();
        };
        entry
            .ancestor_origins
            .iter()
            .map(Origin::ascii_serialization)
            .collect()
    }

    fn length_of(&self, id: WindowId) -> usize {
        let tree = self.tree.borrow();
        tree.frames.keys().filter(|(p, _)| *p == id).count()
    }

    fn children_of(&self, id: WindowId) -> Vec<(WindowId, String)> {
        let tree = self.tree.borrow();
        let Some(entry) = tree.windows.get(&id) else {
            return Vec::new();
        };
        let window = |(iframe, name): &(NodeId, Box<str>)| {
            let frame = tree.frames.get(&(id, *iframe))?;
            Some((frame.id, name.to_string()))
        };
        entry.frames.iter().filter_map(window).collect()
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
            if tree.windows.contains_key(&id) {
                return None;
            }
            if !frames::early::fits(tree.nurseries.len()) {
                if !tree.discard_detached_blanks(self.own, doc) {
                    return None;
                }
                // Dropping a window releases its slot and can close nested
                // windows. Never hold the tree borrow through that work.
                drop(tree);
                WindowTree::bury(&self.tree);
                tree = self.tree.borrow_mut();
                if !frames::early::fits(tree.nurseries.len())
                    || tree.windows.get(&self.own)?.document != self.document
                {
                    return None;
                }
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
    /// The window of a frame in another process is one of `url` from now on.
    pub(crate) fn rehome(&mut self, proxy: WindowId, url: &Url) {
        if let Some(entry) = self.windows.get_mut(&proxy) {
            // A sandbox stays opaque wherever it goes.
            if !entry.origin.is_opaque() {
                entry.origin = Origin::of(url);
            }
            entry.url = url.clone();
        }
        if let Some((_, out)) = self.remote.get_mut(&proxy) {
            out.clear();
        }
        self.queue.retain(|w| !w.is_mail_for(proxy));
        self.ports.retain(|_, p| p.owner != Some(proxy));
        self.links.retain(|(window, _), _| *window != proxy);
    }
    /// Called only after message_for verified the actual target origin. The ports that the message
    /// transfers stay here as those of the proxy, and what comes to them goes the same way.
    pub(crate) fn forward_remote(&mut self, target: WindowId, init: &MessageEventInit) -> bool {
        let Some((peer, out)) = self.remote.get(&target) else {
            return false;
        };
        let (route, ports) = (init.data.route(), init.data.ports());
        let to = route.and_then(|(id, _)| {
            let mut links = self.links.iter();
            let link = links.find(|((proxy, _), port)| *proxy == target && **port == id);
            link.map(|((_, name), _)| *name)
        });
        let linked = self.links.keys().filter(|(p, _)| *p == target).count();
        let fits = match route {
            Some(_) => to.is_some(),
            None => init.source == Some(*peer),
        } && out.len() < MAX_WAITING
            && linked + ports.len() <= MAX_LINKS
            && (ports.iter()).all(|id| self.ports.get(id).is_some_and(|p| p.owner.is_none()));
        let Some(data) = fits.then(|| init.data.to_remote()).flatten() else {
            return true;
        };
        let text = if to.is_none() && ports.is_empty() {
            data
        } else {
            let to = to.map(PortName::text).unwrap_or_default();
            let ports: Vec<String> = ports.iter().map(u64::to_string).collect();
            format!("@{to}:{} {data}", ports.join(","))
        };
        if out.iter().map(String::len).sum::<usize>() + text.len() > MAX_WAITING_BYTES {
            return true;
        }
        for id in ports {
            if let Some(port) = self.ports.get_mut(id) {
                (port.owner, port.started) = (Some(target), true);
                let name = PortName {
                    ours: true,
                    number: *id,
                };
                self.links.insert((target, name), *id);
            }
        }
        if let Some((_, out)) = self.remote.get_mut(&target) {
            out.push(text);
        }
        true
    }

    /// Sends what waits for `proxy` and its ports now, and says which of those ports have nobody
    /// here any more.
    fn hand_over(&mut self, proxy: WindowId) {
        loop {
            // A message can take the port along that others wait for.
            let queue = std::mem::take(&mut self.queue);
            let (mail, rest): (VecDeque<_>, VecDeque<_>) = queue.into_iter().partition(|w| {
                let Work::Message { data, .. } = w else {
                    return false;
                };
                match data.route() {
                    Some((id, _)) => self.ports.get(&id).is_some_and(|p| p.owner == Some(proxy)),
                    None => w.is_mail_for(proxy),
                }
            });
            self.queue = rest;
            if mail.is_empty() {
                break;
            }
            for work in mail {
                if let Some((_, init)) = self.message_for(&work) {
                    self.forward_remote(proxy, &init);
                }
            }
        }
        let mut closed = self.links.clone();
        closed.retain(|(window, _), id| {
            let peer = self.ports.get(id).and_then(|p| p.peer);
            *window == proxy && !peer.is_some_and(|p| self.ports.contains_key(&p))
        });
        for ((_, name), id) in closed {
            let Some((_, out)) = self.remote.get_mut(&proxy) else {
                return;
            };
            if out.len() < MAX_WAITING {
                out.push(format!("!{}", name.text()));
                self.links.remove(&(proxy, name));
                self.ports.remove(&id);
            }
        }
    }

    /// Takes in one line from the other side of `proxy`, for the window `target` or a port. The
    /// other side checks what it writes, so what is no message was not written by a page.
    fn take_in(&mut self, (proxy, target): (WindowId, WindowId), line: &str) -> Option<()> {
        let sender_origin = self.windows.get(&proxy)?.origin.clone();
        let (to, ports, data) = match Line::read(line)? {
            Line::Closed(name) => {
                let id = self.links.remove(&(proxy, name))?;
                self.ports.remove(&id);
                return Some(());
            }
            Line::Message { to, ports, data } => (to, ports, data),
        };
        // Only a port that went this way can be named, and what comes is for its peer here.
        let to = match to {
            Some(name) => Some(self.ports.get(self.links.get(&(proxy, name))?)?.peer?),
            None => None,
        };
        let names: Vec<_> = (ports.iter())
            .map(|&number| {
                let ours = false;
                (proxy, PortName { ours, number })
            })
            .collect();
        let linked = self.links.keys().filter(|(p, _)| *p == proxy).count();
        let new = names.iter().enumerate();
        if linked + names.len() > MAX_LINKS
            || self.ports.len() + 2 * names.len() > MAX_PORTS
            || !{ new }.all(|(i, n)| !self.links.contains_key(n) && !names[..i].contains(n))
        {
            return None;
        }
        let first = self.next_port;
        let last = first.checked_add(2 * names.len() as u64)?;
        let ports: Vec<u64> = (first..last).step_by(2).map(|n| n + 1).collect();
        let mut data = Message::from_remote(data, ports.clone())?;
        if let Some(id) = to {
            data = data.to(id, false);
        }
        self.next_port = last;
        for (name, id) in names.into_iter().zip(ports) {
            let port = |owner, peer| Port {
                owner,
                peer: Some(peer),
                name: None,
                started: owner.is_some(),
            };
            self.ports.insert(id, port(None, id + 1));
            self.ports.insert(id + 1, port(Some(proxy), id));
            self.links.insert(name, id + 1);
        }
        self.push(Work::Message {
            target,
            target_origin: TargetOrigin::Any,
            sender: proxy,
            sender_origin,
            data,
        });
        Some(())
    }

    /// Takes in `input` and gives what waits for the other side, as much as goes at once (see
    /// [`MAX_MAIL`]). The rest goes with the next exchange.
    pub(crate) fn exchange(&mut self, proxy: WindowId, input: &[String]) -> Option<Vec<String>> {
        // What was written in this turn goes along: there is no next one for a page that leaves.
        self.hand_over(proxy);
        let (target, out) = self.remote.get_mut(&proxy)?;
        let target = *target;
        let mut left = MAX_MAIL_BYTES;
        let fits = |text: &&String| {
            left = left.saturating_sub(text.len() + 1);
            left > 0
        };
        let count = out.iter().take(MAX_MAIL).take_while(fits).count();
        let output = out.drain(..count).collect();
        for line in input {
            self.take_in((proxy, target), line);
        }
        Some(output)
    }
}

/// The tree of a page with a frame in another process: the page's window and its proxy.
fn linked() -> (WindowTree, WindowId, WindowId) {
    let mut tree = WindowTree::default();
    let top_origin = Origin::of(&Url::parse("https://a.test/").expect("a constant"));
    for (id, url) in [(1, "https://a.test/"), (2, "https://b.test/")] {
        let url = Url::parse(url).expect("a constant");
        let entry = Entry {
            document: id,
            parent: (id == 2).then_some(1),
            iframe: None,
            origin: Origin::of(&url),
            ancestor_origins: if id == 2 {
                vec![top_origin.clone()]
            } else {
                Vec::new()
            },
            url,
            activated_at: None,
            sticky: false,
            entered: false,
            storage: Weak::new(),
            frames: Vec::new(),
        };
        tree.windows.insert(id, entry);
    }
    tree.proxy(2, 1);
    (tree, 1, 2)
}

/// Gives `mail` to the page of a frame in another process, for the fuzzer. The page keeps the ports
/// of one round and writes to them, and sends those of the next back. Panics when a bound does not
/// hold.
#[doc(hidden)]
pub fn exercise_mail(mail: &[Vec<String>]) {
    let (mut tree, page, proxy) = linked();
    for (round, lines) in mail.iter().enumerate() {
        let out = tree.exchange(proxy, lines).expect("a live frame");
        assert!(out.iter().all(|line| Line::read(line).is_some()));
        for work in tree.take_work(MAX_DELIVERED_PER_PUMP) {
            let Work::Message { data, .. } = &work else {
                continue;
            };
            // One for a port that is gone is dropped.
            let Some((to, init)) = tree.message_for(&work) else {
                assert!(data.route().is_some());
                continue;
            };
            // One for a port that the page sent back goes out again.
            if tree.forward_remote(to, &init) {
                continue;
            }
            assert_eq!(to, page);
            let mut answers = vec![];
            if round % 2 == 1 {
                answers.push((proxy, data.clone()));
            } else {
                for id in data.ports() {
                    let port = tree.ports.get_mut(id).expect("a port on its way");
                    assert!(port.owner.is_none());
                    (port.owner, port.started) = (Some(page), true);
                    let peer = port.peer.expect("a pair");
                    let answer = Message::from_remote("{\"root\":1}", vec![]).expect("a number");
                    answers.push((page, answer.to(peer, false)));
                }
            }
            for (target, data) in answers {
                tree.push(Work::Message {
                    target,
                    target_origin: TargetOrigin::Any,
                    sender: page,
                    sender_origin: Origin::opaque(),
                    data,
                });
            }
        }
        assert!(tree.links.len() <= MAX_LINKS && tree.ports.len() <= MAX_PORTS);
        for ((window, _), id) in &tree.links {
            assert_eq!((*window, tree.ports[id].owner), (proxy, Some(proxy)));
        }
        tree.hold(vec![]);
    }
}

impl crate::Page {
    /// The user has put the focus in the frame document that has it now, if one has.
    pub(crate) fn user_enters(&self, windows: &Tree) {
        let frame = (self.focused_frame.as_ref()).and_then(|p| self.subframes.frame_at(p));
        if let Some(window) = frame.and_then(|f| f.window()) {
            windows.borrow_mut().enter(window);
        }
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
        let tree = WindowTree::new_tree(Rc::new(crate::AllowAll));
        let a = origin("https://a.test/");
        let b = origin("https://b.test/");
        let top = WindowTree::register(&tree, None, ReferrerPolicy::Default, at(a.clone()));
        let mut doc = lode_dom::Document::new();
        let nodes: Vec<_> = (0..4)
            .map(|_| doc.create_element("iframe", vec![]))
            .collect();
        let n = |i: usize| nodes[i];
        let same = WindowTree::register(
            &tree,
            Some((top.id(), n(1))),
            ReferrerPolicy::Default,
            at(a.clone()),
        );
        let deep = WindowTree::register(
            &tree,
            Some((same.id(), n(1))),
            ReferrerPolicy::Default,
            at(a.clone()),
        );
        let cross = WindowTree::register(
            &tree,
            Some((top.id(), n(2))),
            ReferrerPolicy::Default,
            at(b.clone()),
        );
        let back = WindowTree::register(
            &tree,
            Some((cross.id(), n(1))),
            ReferrerPolicy::Default,
            at(a),
        );
        let cross_child = WindowTree::register(
            &tree,
            Some((cross.id(), n(2))),
            ReferrerPolicy::Default,
            at(b),
        );
        let sandboxed = WindowTree::register(
            &tree,
            Some((top.id(), n(3))),
            ReferrerPolicy::Default,
            at(Origin::opaque()),
        );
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
    fn ancestor_origins_are_the_parents_nearest_first_and_capped() {
        let f = fixture();
        assert_eq!(f.top.context().ancestor_origins(), Vec::<String>::new());
        assert_eq!(f.same.context().ancestor_origins(), ["https://a.test"]);
        assert_eq!(
            f.deep.context().ancestor_origins(),
            ["https://a.test", "https://a.test"]
        );
        assert_eq!(f.cross.context().ancestor_origins(), ["https://a.test"]);
        assert_eq!(
            f.back.context().ancestor_origins(),
            ["https://b.test", "https://a.test"]
        );
        assert_eq!(
            f.cross_child.context().ancestor_origins(),
            ["https://b.test", "https://a.test"]
        );
        assert_eq!(f.sandboxed.context().ancestor_origins(), ["https://a.test"]);
        let mut doc = lode_dom::Document::new();
        let iframe = doc.create_element("iframe", vec![]);
        let opaque_child = WindowTree::register(
            &f.tree,
            Some((f.sandboxed.id(), iframe)),
            ReferrerPolicy::Default,
            at(origin("https://c.test/")),
        );
        assert_eq!(
            opaque_child.context().ancestor_origins(),
            ["null", "https://a.test"]
        );

        let tree = WindowTree::new_tree(Rc::new(crate::AllowAll));
        let mut doc = lode_dom::Document::new();
        let mut parent: Option<WindowId> = None;
        let mut handles = Vec::new();
        for _ in 0..300 {
            let iframe = doc.create_element("iframe", vec![]);
            let handle = WindowTree::register(
                &tree,
                parent.map(|p| (p, iframe)),
                ReferrerPolicy::Default,
                at(origin("https://a.test/")),
            );
            parent = Some(handle.id());
            handles.push(handle);
        }
        assert_eq!(
            handles.last().unwrap().context().ancestor_origins().len(),
            256
        );
    }

    #[test]
    fn ancestor_origins_are_a_snapshot_when_an_ancestor_navigates() {
        let tree = WindowTree::new_tree(Rc::new(crate::AllowAll));
        let mut doc = lode_dom::Document::new();
        let a = origin("https://a.test/");
        let b = origin("https://b.test/");
        let c = origin("https://c.test/");
        let top = WindowTree::register(&tree, None, ReferrerPolicy::Default, at(a.clone()));
        let mid_iframe = doc.create_element("iframe", vec![]);
        let mid = WindowTree::register(
            &tree,
            Some((top.id(), mid_iframe)),
            ReferrerPolicy::Default,
            at(b.clone()),
        );
        let child_iframe = doc.create_element("iframe", vec![]);
        let child = WindowTree::register(
            &tree,
            Some((mid.id(), child_iframe)),
            ReferrerPolicy::Default,
            at(c.clone()),
        );
        assert_eq!(
            child.context().ancestor_origins(),
            ["https://b.test", "https://a.test"]
        );
        // The ancestor navigates to another origin: a new document in the same window. The
        // child keeps the list taken when its own document was created.
        let mid2 = WindowTree::register(
            &tree,
            Some((top.id(), mid_iframe)),
            ReferrerPolicy::Default,
            at(origin("https://d.test/")),
        );
        assert_eq!(
            child.context().ancestor_origins(),
            ["https://b.test", "https://a.test"]
        );
        drop(mid2);
        drop(mid);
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
        let message = || Message::from_remote(r#"{"root":1}"#, vec![]).expect("a number");
        top.post(id, TargetOrigin::Any, message());
        assert!(f.tree.borrow().has_work());
        let b = || at(origin("https://b.test/"));
        let first = WindowTree::register(
            &f.tree,
            Some((f.top.id(), node)),
            ReferrerPolicy::Default,
            b(),
        );
        assert_eq!(first.id(), id);
        // What was sent to the blank document does not reach the next one.
        assert!(!f.tree.borrow().has_work());
        assert_eq!(top.url_of(id), None);
        let inner = first.context().content_window(nodes[1]).unwrap();
        // The next document comes before the first one is dropped.
        let second = WindowTree::register(
            &f.tree,
            Some((f.top.id(), node)),
            ReferrerPolicy::Default,
            b(),
        );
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
        let tree = WindowTree::new_tree(Rc::new(crate::AllowAll));
        let o = Origin::opaque();
        let top = WindowTree::register(&tree, None, ReferrerPolicy::Default, at(o.clone()));
        let iframe = lode_dom::Document::new().root();
        let child = WindowTree::register(
            &tree,
            Some((top.id(), iframe)),
            ReferrerPolicy::Default,
            at(o),
        );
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
        let new_top = WindowTree::register(
            &f.tree,
            None,
            ReferrerPolicy::Default,
            at(origin("https://a.test/")),
        );
        f.tree.borrow_mut().notify_activation(f.same.id(), now);
        assert!(!f.tree.borrow().transient_activation(f.same.id(), now));
        f.tree.borrow_mut().notify_activation(new_top.id(), now);
        assert!(!f.tree.borrow().transient_activation(f.top.id(), now));
    }

    fn mail(lines: &[&str]) -> Vec<String> {
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_port_from_another_process_is_one_of_that_link_only() {
        let (mut tree, page, proxy) = linked();
        tree.exchange(proxy, &mail(&[r#"@:5 {"root":["port",0]}"#]))
            .unwrap();
        let Some(Work::Message { data, target, .. }) = tree.queue.pop_front() else {
            panic!("no message");
        };
        let port = data.ports()[0];
        assert_eq!((target, tree.ports.len()), (page, 2));
        // Its peer hears what comes to it, and nothing comes to any other port.
        let own = 1000;
        for id in [own, own + 1] {
            let peer = Some(if id == own { own + 1 } else { own });
            let port = Port {
                owner: Some(page),
                peer,
                name: None,
                started: true,
            };
            tree.ports.insert(id, port);
        }
        let lines = [
            r#"@o5: {"root":1}"#,
            r#"@y5: {"root":2}"#,
            r#"@o6: {"root":2}"#,
            r#"@y1000: {"root":2}"#,
            r#"@o1000: {"root":2}"#,
            r#"@o+5: {"root":2}"#,
            r#"@:5 {"root":2}"#,
            r#"@:7,7 {"root":2}"#,
            r#"@:8 {"root":["port",1]}"#,
            r#"@:-1 {"root":2}"#,
            r#"@: "#,
            r#"@"#,
            "!y1000",
            "!o6",
            "!",
        ];
        tree.exchange(proxy, &mail(&lines)).unwrap();
        assert_eq!((tree.queue.len(), tree.ports.len()), (1, 4));
        let Some(Work::Message { data, .. }) = tree.queue.pop_front() else {
            panic!("no message");
        };
        assert_eq!(data.route(), Some((port, false)));
        // The page answers, and closes it.
        let peer = tree.ports[&port].peer.unwrap();
        tree.push(Work::Message {
            target: page,
            target_origin: TargetOrigin::Any,
            sender: page,
            sender_origin: origin("https://a.test/"),
            data: Message::from_remote(r#"{"root":3}"#, vec![])
                .unwrap()
                .to(peer, false),
        });
        tree.ports.remove(&port);
        let out = tree.exchange(proxy, &[]).unwrap();
        assert_eq!(out, [r#"@y5: {"nodes":[],"root":3.0}"#, "!y5"]);
        assert_eq!((tree.ports.len(), tree.links.len()), (2, 0));
    }

    #[test]
    fn another_process_cannot_take_all_the_ports() {
        let (mut tree, _, proxy) = linked();
        for i in 0..100 {
            let line = format!(r#"@:{} {{"root":1}}"#, i);
            tree.exchange(proxy, &[line]).unwrap();
        }
        assert_eq!(tree.links.len(), MAX_LINKS);
        assert_eq!(tree.ports.len(), 2 * MAX_LINKS);
        // Another document in the frame starts afresh.
        tree.rehome(proxy, &Url::parse("https://c.test/").unwrap());
        assert!(tree.links.is_empty());
        assert!(tree.ports.values().all(|p| p.owner.is_none()));
    }
}
