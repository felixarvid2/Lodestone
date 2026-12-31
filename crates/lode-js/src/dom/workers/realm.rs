//! The worker's side of its page: the port and fetch hosts of the context on the worker's thread.
//! They own nothing of the page. What the page has to do for the worker goes through the pipe as
//! owned data, and the page does it under its own policy, origin and limits.
use super::pipe::{Moved, Out, SocketOp};
use super::*;
use crate::dom::fetch::{
    Completion, Failure, FetchHost, FetchProgress, Guards, Request, SocketData, SocketEvent,
    SocketTask, SourceError, SourceEvent, SourceTask,
};
use crate::dom::windows::{TargetOrigin, WindowId, WindowsHost};
use lode_dom::{Document, NodeId};
use std::collections::{HashMap, HashSet};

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
    next_socket: Cell<u64>,
    /// The sockets that failed here. Their `close` event is on its way.
    failed: RefCell<HashSet<u64>>,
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
            next_socket: Cell::new(0),
            failed: RefCell::default(),
        }
    }

    /// Sends the page a request with a number of its own.
    fn ask(&self, out: impl FnOnce(u64) -> Out) -> Option<u64> {
        let id = self.next_request.get();
        if self.pending.borrow().len() >= MAX_PENDING || !self.pipe.send(out(id)) {
            return None;
        }
        self.next_request.set(id + 1);
        self.pending.borrow_mut().push(id);
        Some(id)
    }

    /// Asks the page for a font. The answer is an [`Item::Fetched`] like that of a `fetch()`.
    pub(super) fn font(&self, url: Url) -> Option<u64> {
        let mut wanted = script(url, fetch::WorkerScript::Font);
        wanted.mode = "cors".into();
        self.ask(|id| Out::Fetch(id, wanted))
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

    /// Whether the page's answer to `id` is still wanted.
    pub(super) fn waits(&self, id: u64) -> bool {
        self.pending.borrow().contains(&id)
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
    fn normalize_local(&self, request: &mut Request) -> Result<(), Failure> {
        (self.0.guards.normalize_local)(request)
    }
    fn normalize(&self, request: &mut Request) -> Result<(), Failure> {
        (self.0.guards.normalize)(request)
    }
    fn safelisted(&self, request: &Request) -> bool {
        (self.0.guards.safelisted)(request)
    }
    /// The page makes the request: its connect-src, its caps, its policy.
    fn start(&self, _: &Document, _: &Url, request: Request) -> Result<u64, Failure> {
        let mut request = request;
        request.script = None;
        self.0
            .ask(|id| Out::Fetch(id, request))
            .ok_or(Failure::Network)
    }
    fn event_source(
        &self,
        _: &Document,
        _: &Url,
        url: Url,
        with_credentials: bool,
    ) -> Result<u64, SourceError> {
        self.0
            .ask(|id| Out::Source(id, url, with_credentials))
            .ok_or(SourceError::Quota)
    }
    fn open_socket(&self, _: &Url, url: Url, protocols: Vec<String>) -> Result<u64, SourceError> {
        let id = self.0.next_socket.get();
        if !(self.0.pipe).send(Out::Socket(id, SocketOp::Open(url, protocols), None)) {
            return Err(SourceError::Quota);
        }
        self.0.next_socket.set(id + 1);
        Ok(id)
    }
    fn send_socket(&self, id: u64, data: SocketData) {
        if self.0.failed.borrow().contains(&id) {
            return;
        }
        let pipe = &self.0.pipe;
        let sent = Packet::charge(&pipe.budget, data.len())
            .is_some_and(|packet| pipe.send(Out::Socket(id, SocketOp::Send(data), Some(packet))));
        if !sent {
            self.fail_socket(id)
        }
    }
    fn close_socket(&self, id: u64, code: Option<(u16, String)>) {
        // Script closes a socket once: after that it is no longer open.
        self.0
            .pipe
            .end(Out::Socket(id, SocketOp::Close(code), None));
    }
    fn fail_socket(&self, id: u64) {
        if self.0.failed.borrow_mut().insert(id) {
            self.0.pipe.end(Out::Socket(id, SocketOp::Fail, None));
        }
    }
    fn abort(&self, id: u64) {
        if self.0.settle(id) {
            self.0.pipe.end(Out::Abort(id));
        }
    }
}

/// The page's side of a worker's request.
pub(super) enum Use {
    /// A `fetch()` or `XMLHttpRequest` of the worker, by its number there.
    Fetch(u64),
    /// An `EventSource`, by its number there.
    Source(u64),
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
        Use::Source(_) => {}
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

/// Does `op` with the socket that the worker `worker` knows as `number`.
pub(super) fn socket(s: &Shared, ctx: &Context, worker: u32, number: u64, op: SocketOp) {
    let (Ok(o), Some(host)) = (owner(ctx), fetch::host_of(ctx)) else {
        return;
    };
    if let SocketOp::Open(url, protocols) = op {
        let opened = navigation::document_url(s)
            .and_then(|source| host.open_socket(&source, url, protocols).ok());
        match opened {
            Some(id) => {
                o.sockets.borrow_mut().insert(id, (worker, number));
            }
            None => {
                let event = SocketEvent::Closed {
                    code: 1006,
                    reason: String::new(),
                    clean: false,
                };
                if let Some(pipe) = o.pipe(worker) {
                    pipe.push(Item::Socket(SocketTask { id: number, event }, None));
                }
            }
        }
        return;
    }
    let found = (o.sockets.borrow().iter())
        .find(|(_, of)| **of == (worker, number))
        .map(|(&id, _)| id);
    let Some(id) = found else { return };
    match op {
        SocketOp::Open(..) => {}
        SocketOp::Send(data) => host.send_socket(id, data),
        SocketOp::Close(code) => host.close_socket(id, code),
        SocketOp::Fail => host.fail_socket(id),
    }
}

/// An event of a WebSocket that the page may hold for one of its workers. Gives back any other.
pub(in crate::dom) fn socket_event(ctx: &Context, mut task: SocketTask) -> Option<SocketTask> {
    let Ok(o) = owner(ctx) else { return Some(task) };
    let id = task.id;
    let Some((worker, number)) = o.sockets.borrow().get(&id).copied() else {
        return Some(task);
    };
    task.id = number;
    if matches!(task.event, SocketEvent::Closed { .. }) {
        o.sockets.borrow_mut().remove(&id);
    }
    o.pass(ctx, worker, Held::Socket(id), Event::Socket(task));
    None
}

/// What the page's host holds for a worker, by the host's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Held {
    Socket(u64),
    Source(u64),
}

pub(super) enum Event {
    Socket(SocketTask),
    Source(SourceTask),
}

impl Event {
    /// The bytes to charge for it. An end always gets through.
    fn size(&self) -> Option<usize> {
        match self {
            Self::Socket(task) => match &task.event {
                SocketEvent::Closed { .. } => None,
                SocketEvent::Message(data) => Some(data.len()),
                SocketEvent::Open { .. } | SocketEvent::Sent(_) => Some(0),
            },
            Self::Source(task) => match &task.event {
                SourceEvent::Closed => None,
                SourceEvent::Message { data, .. } => Some(data.len()),
                _ => Some(0),
            },
        }
    }

    fn item(self, packet: Option<Packet>) -> Item {
        match self {
            Self::Socket(task) => Item::Socket(task, packet),
            Self::Source(task) => Item::Source(task, packet),
        }
    }
}

impl Owner {
    /// Hands an event to its worker. When that has more to take than the budget allows, the event
    /// waits here and the host keeps the following ones, so that the server has to wait too.
    fn pass(&self, ctx: &Context, worker: u32, from: Held, event: Event) {
        let mut waiting = self.waiting.borrow_mut();
        if !waiting.iter().any(|(_, of, _)| *of == from) {
            let Some(event) = self.push(worker, event) else {
                return;
            };
            hold(ctx, from, true);
            waiting.push_back((worker, from, event));
            return;
        }
        waiting.push_back((worker, from, event));
    }

    /// Gives back the event if there is no room for it now.
    fn push(&self, worker: u32, event: Event) -> Option<Event> {
        let pipe = self.pipe(worker)?;
        let packet = match event.size() {
            Some(bytes) => match Packet::charge(&self.budget, bytes) {
                None => return Some(event),
                packet => packet,
            },
            None => None,
        };
        pipe.push(event.item(packet));
        None
    }

    /// Hands over the events that there is room for now.
    pub(super) fn pass_waiting(&self, ctx: &Context) {
        let mut waiting = self.waiting.borrow_mut();
        while let Some((worker, from, event)) = waiting.pop_front() {
            if let Some(event) = self.push(worker, event) {
                waiting.push_front((worker, from, event));
                return;
            }
            if !waiting.iter().any(|(_, of, _)| *of == from) {
                hold(ctx, from, false);
            }
        }
    }
}

/// Whether the host keeps the events of `what` to itself.
pub(super) fn hold(ctx: &Context, what: Held, on: bool) {
    if let Some(host) = fetch::host_of(ctx) {
        match what {
            Held::Socket(id) => host.hold_socket(id, on),
            Held::Source(id) => host.hold_source(id, on),
        }
    }
}

/// Opens an EventSource for the worker `worker`, which knows it as `number`.
pub(super) fn source(s: &Shared, ctx: &Context, worker: u32, number: u64, url: Url, with: bool) {
    let Ok(o) = owner(ctx) else { return };
    let opened = (|| {
        let source = navigation::document_url(s)?;
        let doc = s.doc().ok()?;
        fetch::host_of(ctx)?
            .event_source(&doc, &source, url, with)
            .ok()
    })();
    if let Some(id) = opened {
        (o.requests.borrow_mut()).insert(id, (worker, Use::Source(number)));
    } else if let Some(pipe) = o.pipe(worker) {
        let event = SourceEvent::Closed;
        pipe.push(Item::Source(SourceTask { id: number, event }, None));
    }
}

/// Like [`socket_event`], for an EventSource.
pub(in crate::dom) fn source_event(ctx: &Context, mut task: SourceTask) -> Option<SourceTask> {
    let Ok(o) = owner(ctx) else { return Some(task) };
    let id = task.id;
    let (worker, number) = match o.requests.borrow().get(&id) {
        Some((worker, Use::Source(number))) => (*worker, *number),
        _ => return Some(task),
    };
    task.id = number;
    if matches!(task.event, SourceEvent::Closed) {
        o.requests.borrow_mut().remove(&id);
    }
    o.pass(ctx, worker, Held::Source(id), Event::Source(task));
    None
}
