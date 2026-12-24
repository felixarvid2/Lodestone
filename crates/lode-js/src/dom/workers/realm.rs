//! The worker's side of its page: the port and fetch hosts of the context on the worker's thread.
//! They own nothing of the page. What the page has to do for the worker goes through the pipe as
//! owned data, and the page does it under its own policy, origin and limits.
use super::pipe::{Moved, Out};
use super::*;
use crate::dom::fetch::{Completion, Failure, FetchHost, FetchProgress, Guards, Request};
use crate::dom::windows::{TargetOrigin, WindowId, WindowsHost};
use lode_dom::{Document, NodeId};
use std::collections::HashMap;

/// Messages that wait in the ports of one worker; more are dropped, as in windows.
const MAX_QUEUED: usize = 4096;
/// Ports of one worker, both ends of a channel counted.
const MAX_PORTS: usize = 128;
/// Requests of one worker without an answer.
const MAX_PENDING: usize = 4096;
/// The numbers of ports made in a worker, clear of the page's.
const FIRST_PORT: u64 = 1 << 48;

/// Marks a worker's context.
pub(in crate::dom) struct Realm(pub(super) Rc<Link>);

/// One end of a channel.
#[derive(Default)]
struct End {
    /// The other end when it is in this worker too, else it is reached through the page.
    peer: Option<u64>,
    started: bool,
    queue: VecDeque<Message>,
}

pub(super) struct Link {
    pub(super) pipe: Arc<Pipe>,
    guards: Guards,
    ends: RefCell<HashMap<u64, End>>,
    next_port: Cell<u64>,
    next_request: Cell<u64>,
    pending: RefCell<Vec<u64>>,
}

impl Link {
    pub(super) fn new(pipe: Arc<Pipe>, guards: Guards) -> Self {
        Self {
            pipe,
            guards,
            ends: RefCell::default(),
            next_port: Cell::new(FIRST_PORT),
            next_request: Cell::new(0),
            pending: RefCell::default(),
        }
    }

    /// Ports that arrive from the page.
    pub(super) fn arrive(&self, keys: &[u64]) {
        let mut ends = self.ends.borrow_mut();
        for &key in keys {
            ends.insert(key, End::default());
        }
    }

    /// A message from the page for the port `key`.
    pub(super) fn receive(&self, key: u64, message: Message) {
        self.arrive(message.ports());
        self.queue(key, message);
    }

    fn queue(&self, key: u64, message: Message) {
        let mut ends = self.ends.borrow_mut();
        if ends.values().map(|e| e.queue.len()).sum::<usize>() < MAX_QUEUED
            && let Some(end) = ends.get_mut(&key)
        {
            end.queue.push_back(message.to(key, false));
        }
    }

    /// The next message for a started port.
    pub(super) fn next_message(&self) -> Option<Message> {
        self.ends
            .borrow_mut()
            .values_mut()
            .filter(|e| e.started)
            .find_map(|e| e.queue.pop_front())
    }

    /// Whether [`Self::next_message`] has one.
    pub(super) fn has_message(&self) -> bool {
        let ends = self.ends.borrow();
        ends.values().any(|e| e.started && !e.queue.is_empty())
    }

    /// Sends a message to the page, with the ports it transfers.
    pub(super) fn post(&self, key: Option<u64>, packet: Packet) {
        let Some(message) = &packet.data else { return };
        let mut late = vec![];
        let moved = {
            let mut ends = self.ends.borrow_mut();
            message
                .ports()
                .iter()
                .map(|&id| {
                    let Some(End { peer, queue, .. }) = ends.remove(&id) else {
                        return Moved::Held(id);
                    };
                    let Some(peer) = peer else {
                        return Moved::Held(id);
                    };
                    if let Some(end) = ends.get_mut(&peer) {
                        end.peer = None;
                    }
                    late.extend(queue.into_iter().map(|m| (peer, m)));
                    Moved::New(peer)
                })
                .collect()
        };
        self.pipe.send(Out::Post(key, packet, moved));
        // What waited in a port follows it.
        for (peer, message) in late {
            if let Some(packet) = Packet::of(&self.pipe.budget, message) {
                self.post(Some(peer), packet);
            }
        }
    }

    /// Whether the page's answer to `id` is still wanted, which it then no longer is.
    pub(super) fn settle(&self, id: u64) -> bool {
        let mut pending = self.pending.borrow_mut();
        let found = pending.iter().position(|&p| p == id);
        found.map(|i| pending.swap_remove(i)).is_some()
    }
}

/// The hosts of the worker's context.
pub(super) struct Host(pub(super) Rc<Link>);

impl WindowsHost for Host {
    fn open_ports(&self, name: Option<String>) -> Option<(u64, u64)> {
        let mut ends = self.0.ends.borrow_mut();
        if name.is_some() || ends.len() + 2 > MAX_PORTS {
            return None;
        }
        let a = self.0.next_port.get();
        let b = a + 1;
        self.0.next_port.set(b + 1);
        for (id, peer) in [(a, b), (b, a)] {
            let peer = Some(peer);
            ends.insert(
                id,
                End {
                    peer,
                    ..End::default()
                },
            );
        }
        Some((a, b))
    }
    fn start_port(&self, id: u64) {
        if let Some(end) = self.0.ends.borrow_mut().get_mut(&id) {
            end.started = true
        }
    }
    fn close_port(&self, id: u64) {
        let end = self.0.ends.borrow_mut().remove(&id);
        if end.is_some_and(|e| e.peer.is_none()) {
            self.0.pipe.send(Out::ClosePort(id));
        }
    }
    fn send_port(&self, id: u64, message: Message) {
        let peer = match self.0.ends.borrow().get(&id) {
            Some(end) => end.peer,
            None => return,
        };
        let Some(peer) = peer else {
            if let Some(packet) = Packet::of(&self.0.pipe.budget, message) {
                self.0.post(Some(id), packet);
            }
            return;
        };
        for port in message.ports() {
            if let Some(end) = self.0.ends.borrow_mut().get_mut(port) {
                end.started = false
            }
        }
        self.0.queue(peer, message);
    }
    fn receive_ports(&self, ids: &[u64]) -> bool {
        let ends = self.0.ends.borrow();
        ids.iter().all(|id| ends.contains_key(id))
    }
    // A worker sees no window.
    fn own(&self) -> WindowId {
        0
    }
    fn parent_of(&self, _: WindowId) -> Option<WindowId> {
        None
    }
    fn top(&self) -> WindowId {
        0
    }
    fn length_of(&self, _: WindowId) -> usize {
        0
    }
    fn closed(&self, _: WindowId) -> bool {
        false
    }
    fn content_window(&self, _: NodeId) -> Option<WindowId> {
        None
    }
    fn post(&self, _: WindowId, _: TargetOrigin, _: Message) {}
}

impl FetchHost for Host {
    fn normalize(&self, request: &mut Request) -> Result<(), Failure> {
        (self.0.guards.normalize)(request)
    }
    fn safelisted(&self, request: &Request) -> bool {
        (self.0.guards.safelisted)(request)
    }
    /// The page makes the request: its connect-src, its caps, its policy.
    fn start(&self, _: &Document, _: &Url, request: Request) -> Result<u64, Failure> {
        let id = self.0.next_request.get();
        if self.0.pending.borrow().len() >= MAX_PENDING
            || !self.0.pipe.send(Out::Fetch(id, request))
        {
            return Err(Failure::Network);
        }
        self.0.next_request.set(id + 1);
        self.0.pending.borrow_mut().push(id);
        Ok(id)
    }
    fn abort(&self, id: u64) {
        if self.0.settle(id) {
            self.0.pipe.send(Out::Abort(id));
        }
    }
}

/// The page's side of a worker's request.
pub(super) enum Use {
    /// A `fetch()` or `XMLHttpRequest` of the worker, by its number there.
    Fetch(u64),
    /// The script of `importScripts` that this ticket waits for.
    Import(u64),
    /// A module that this ticket waits for.
    Module(u64),
    /// The worker's own script.
    Main,
}

fn imported(done: Completion) -> Option<super::pipe::Imported> {
    let r = done.result.ok()?;
    let bytes = r.body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&r.body);
    Some(super::pipe::Imported {
        text: String::from_utf8_lossy(bytes).into_owned(),
        url: Url::parse(&r.url).ok()?,
    })
}

/// The answer to a request of the page for one of its workers. Gives back any other.
pub(in crate::dom) fn fetched(ctx: &Context, mut done: Completion) -> Option<Completion> {
    let Ok(o) = owner(ctx) else { return Some(done) };
    let Some((worker, purpose)) = o.requests.borrow_mut().remove(&done.id) else {
        return Some(done);
    };
    let mut routes = o.routes.borrow_mut();
    let route = routes.iter_mut().find(|r| r.id == worker)?;
    match purpose {
        Use::Fetch(id) => {
            done.id = id;
            route.pipe.push(Item::Fetched(done));
        }
        Use::Import(ticket) => route.pipe.imported(ticket, imported(done)),
        Use::Module(ticket) => route.pipe.push(Item::Module(ticket, imported(done))),
        Use::Main => {
            if let Some((start, _)) = &mut route.start {
                *start = Start::Loaded(done.result.ok());
            }
        }
    }
    None
}

/// Like [`fetched`], for the progress of an `XMLHttpRequest`.
pub(in crate::dom) fn progress(ctx: &Context, mut p: FetchProgress) -> Option<FetchProgress> {
    let Ok(o) = owner(ctx) else { return Some(p) };
    let (worker, id) = match o.requests.borrow().get(&p.id) {
        Some((worker, Use::Fetch(id))) => (*worker, *id),
        Some(_) => return None,
        None => return Some(p),
    };
    p.id = id;
    let routes = o.routes.borrow();
    let route = routes.iter().find(|r| r.id == worker)?;
    route.pipe.push(Item::Progress(p));
    None
}
