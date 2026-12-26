//! A route is a capability for one generation of one document. The executor
//! holds only its pipe, never the owner's route table or a handle of the page's context.
use super::*;
use crate::ConsoleLevel;
use crate::dom::fetch::{Completion, FetchProgress, Request, SocketData, SocketTask, SourceTask};
use std::{
    sync::{Condvar, Mutex, MutexGuard},
    time::Instant,
};

const MESSAGES: usize = 16_384;
const BYTES: usize = 64 << 20;
/// What a worker may have waiting for its page, messages included.
const REPLIES: usize = 16_384;

#[derive(Default, Debug)]
struct Counts {
    live: usize,
    messages: usize,
    bytes: usize,
}

/// One shared budget per view, including its subframes and stopping workers.
#[derive(Clone, Default, Debug)]
pub struct Budget(Arc<Mutex<Counts>>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) struct Slot(Budget);

impl Budget {
    pub(super) fn reserve(&self) -> Option<Slot> {
        let mut used = lock(&self.0);
        if used.live >= MAX_WORKERS {
            return None;
        }
        used.live += 1;
        Some(Slot(self.clone()))
    }
    /// Workers that run, start or stop.
    pub fn live(&self) -> usize {
        lock(&self.0).live
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        lock(&self.0.0).live -= 1;
    }
}

/// The charge of one message. Reserve before traversing getters. Reconcile the exact charge
/// before enqueueing. Neither clone nor callbacks run under the budget lock.
pub(super) struct Packet {
    budget: Budget,
    pub bytes: usize,
    pub data: Option<Message>,
}

impl Drop for Packet {
    fn drop(&mut self) {
        let mut used = lock(&self.budget.0);
        used.messages -= 1;
        used.bytes -= self.bytes;
    }
}

impl Packet {
    pub(super) fn reserve(budget: &Budget) -> Option<Self> {
        let mut used = lock(&budget.0);
        if used.messages >= MESSAGES || used.bytes >= BYTES {
            return None;
        }
        let bytes = (BYTES - used.bytes).min(super::super::navigation::state::MAX_DATA_BYTES);
        used.bytes += bytes;
        used.messages += 1;
        drop(used);
        Some(Self {
            budget: budget.clone(),
            bytes,
            data: None,
        })
    }

    /// Takes a copy of at most [`Self::bytes`].
    pub(super) fn fill(mut self, message: Message) -> Self {
        let charge = message.charge();
        lock(&self.budget.0).bytes -= self.bytes - charge;
        self.bytes = charge;
        self.data = Some(message);
        self
    }

    /// The charge of `bytes` that wait without a message, when there is room for them.
    pub(super) fn charge(budget: &Budget, bytes: usize) -> Option<Self> {
        let mut used = lock(&budget.0);
        if used.messages >= MESSAGES || used.bytes + bytes > BYTES {
            return None;
        }
        used.bytes += bytes;
        used.messages += 1;
        drop(used);
        Some(Self {
            budget: budget.clone(),
            bytes,
            data: None,
        })
    }

    /// The packet of a message that is already copied, when there is room for it.
    pub(super) fn of(budget: &Budget, message: Message) -> Option<Self> {
        let packet = Self::reserve(budget)?;
        (message.charge() <= packet.bytes).then(|| packet.fill(message))
    }
}

/// What the page sends its worker.
pub(super) enum Item {
    /// For the worker's global object. The ports of the message have the page's numbers.
    Message(Packet),
    /// For the port with this key.
    Port(u64, Packet),
    Fetched(Completion),
    Progress(FetchProgress),
    /// The answer to [`Out::Module`].
    Module(u64, Option<Imported>),
    /// An event of a WebSocket or an EventSource that the page holds for the worker, which knows
    /// it by the number here. The end of one is not charged.
    Socket(SocketTask, Option<Packet>),
    Source(SourceTask, Option<Packet>),
}

/// What a worker does with a WebSocket.
pub(super) enum SocketOp {
    Open(Url, Vec<String>),
    Send(SocketData),
    Close(Option<(u16, String)>),
    Fail,
}

/// A port that a worker transfers to its page.
#[derive(Clone, Copy, Debug)]
pub(super) enum Moved {
    /// The one that the page knows by this key.
    Held(u64),
    /// One made in the worker. Its other end stays there, with this key.
    New(u64),
}

/// What a worker sends its page.
pub(super) enum Out {
    /// A message of the global `postMessage` (no key) or of the port with the key.
    Post(Option<u64>, Packet, Vec<Moved>),
    ClosePort(u64),
    Fetch(u64, Request),
    Abort(u64),
    /// An EventSource, whose number is one of the requests', with its credentials flag.
    Source(u64, Url, bool),
    /// What a message to send weighs is charged until the page has it.
    Socket(u64, SocketOp, Option<Packet>),
    Import(u64, Url),
    /// A module of the worker's graphs, which it does not block for.
    Module(u64, Url),
    Error(String, String),
    Log(ConsoleLevel, String),
}

/// A script of `importScripts`, or a module.
pub(super) struct Imported {
    pub text: String,
    /// After redirects.
    pub url: Url,
}

#[derive(Default)]
struct Queues {
    inbox: VecDeque<Item>,
    replies: VecDeque<Out>,
    /// The answer to the import the worker waits for.
    imported: Option<(u64, Option<Imported>)>,
    busy: bool,
    closing: bool,
    finished: bool,
    error: bool,
    cancelled: bool,
}

pub(super) struct Pipe {
    pub(super) budget: Budget,
    wake: Arc<dyn Fn() + Send + Sync>,
    queue: Mutex<Queues>,
    ready: Condvar,
}

impl Pipe {
    pub(super) fn new(budget: Budget, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            budget,
            wake,
            queue: Mutex::default(),
            ready: Condvar::new(),
        }
    }

    pub(super) fn pending(&self) -> bool {
        let q = lock(&self.queue);
        q.busy || q.closing || q.finished || !q.inbox.is_empty() || !q.replies.is_empty()
    }

    /// To the worker.
    pub(super) fn push(&self, item: Item) {
        let mut q = lock(&self.queue);
        if q.cancelled || q.closing || q.finished {
            return;
        }
        q.inbox.push_back(item);
        self.ready.notify_one();
    }

    /// To the page. Whether it was taken.
    pub(super) fn send(&self, out: Out) -> bool {
        let mut q = lock(&self.queue);
        if q.cancelled || q.finished || q.replies.len() >= REPLIES {
            return false;
        }
        q.replies.push_back(out);
        drop(q);
        (self.wake)();
        true
    }

    /// To the page, however much waits: the end of something that it already has. The caller sends
    /// each end once.
    pub(super) fn end(&self, out: Out) {
        let mut q = lock(&self.queue);
        if q.cancelled || q.finished {
            return;
        }
        q.replies.push_back(out);
        drop(q);
        (self.wake)();
    }

    pub(super) fn take(&self, id: u32) -> Option<Delivery> {
        let mut q = lock(&self.queue);
        if let Some(out) = q.replies.pop_front() {
            return Some(Delivery::Out(id, out));
        }
        q.finished.then_some(Delivery::End(id, q.error))
    }

    pub(super) fn cancelled(&self) -> bool {
        lock(&self.queue).cancelled
    }

    /// Whether the worker is to stop.
    pub(super) fn closing(&self) -> bool {
        lock(&self.queue).closing
    }

    pub(super) fn stop(&self, cancel: bool) {
        let mut q = lock(&self.queue);
        q.closing = true;
        q.inbox.clear();
        if cancel {
            q.cancelled = true;
            q.replies.clear();
        }
        self.ready.notify_one();
    }

    /// The next item, if there is one now. The worker counts as busy until [`Self::wait`].
    pub(super) fn poll(&self) -> Option<Item> {
        lock(&self.queue).inbox.pop_front()
    }

    /// Marks the worker as running, before its thread starts.
    pub(super) fn start(&self) {
        lock(&self.queue).busy = true
    }

    /// The next item. The executor sleeps without occupying the view's network pool: until there
    /// is one, until `limit` (its next timer) or until it is told to stop.
    pub(super) fn wait(&self, limit: Option<Duration>) -> Option<Item> {
        let until = limit.map(|l| Instant::now() + l);
        let mut q = lock(&self.queue);
        q.busy = false;
        let item = loop {
            if q.closing {
                break None;
            }
            if let Some(item) = q.inbox.pop_front() {
                break Some(item);
            }
            q = match until {
                None => self.ready.wait(q).unwrap_or_else(|e| e.into_inner()),
                Some(until) => {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break None;
                    }
                    self.ready
                        .wait_timeout(q, left)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
            };
        };
        q.busy = true;
        item
    }

    /// Answers [`Self::import`].
    pub(super) fn imported(&self, ticket: u64, script: Option<Imported>) {
        lock(&self.queue).imported = Some((ticket, script));
        self.ready.notify_one();
    }

    /// Blocks the worker's thread until the page has the script of `url`. The page never waits
    /// for a worker, so this ends.
    pub(super) fn import(&self, ticket: u64, url: Url, limit: Duration) -> Option<Imported> {
        if !self.send(Out::Import(ticket, url)) {
            return None;
        }
        let until = Instant::now() + limit;
        let mut q = lock(&self.queue);
        loop {
            if let Some((wanted, script)) = q.imported.take()
                && wanted == ticket
            {
                return script;
            }
            let left = until.saturating_duration_since(Instant::now());
            if q.cancelled || left.is_zero() {
                return None;
            }
            q = self
                .ready
                .wait_timeout(q, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    pub(super) fn finish(&self, error: bool) {
        let mut q = lock(&self.queue);
        q.inbox.clear();
        if q.cancelled {
            return;
        }
        q.finished = true;
        q.error = error;
        drop(q);
        (self.wake)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn view_quota_recovers_on_drop() {
        let budget = Budget::default();
        let slots: Vec<_> = (0..MAX_WORKERS)
            .map(|_| budget.reserve().unwrap())
            .collect();
        assert!(budget.clone().reserve().is_none());
        drop(slots);
        assert!(budget.reserve().is_some());
    }
}

#[cfg(test)]
mod lifetime {
    use super::*;

    #[test]
    fn replaced_document_drops_both_queues_and_rejects_late_replies() {
        let budget = Budget::default();
        let wake = Arc::new(|| {});
        let old = Arc::new(Pipe::new(budget.clone(), wake.clone()));
        let route = Route {
            id: 1,
            start: Some((Start::Blob("blob:old".into()), budget.reserve().unwrap())),
            module: None,
            credentials: "same-origin",
            name: String::new(),
            pipe: old.clone(),
        };
        {
            let packet = || Packet {
                budget: budget.clone(),
                bytes: 8,
                data: None,
            };
            let mut used = lock(&budget.0);
            used.bytes = 16;
            used.messages = 2;
            let mut queue = lock(&old.queue);
            queue.inbox.push_back(Item::Message(packet()));
            queue.replies.push_back(Out::Post(None, packet(), vec![]));
        }
        drop(route);
        let fresh = Pipe::new(budget.clone(), wake);
        old.finish(true);
        assert!(old.cancelled());
        assert!(old.take(1).is_none());
        assert!(fresh.take(1).is_none());
        let used = lock(&budget.0);
        assert_eq!((used.live, used.messages, used.bytes), (0, 0, 0));
    }
}
