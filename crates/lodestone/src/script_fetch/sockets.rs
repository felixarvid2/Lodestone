//! The WebSocket connections of one document. Each opening passes the same checks as a request
//! of `fetch()`: URL policy and mixed content, CSP `connect-src` and the embedder's policy. The
//! transport owns the network; here is what the page has not taken yet. A refusal looks like any
//! other failed connection to script.
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
};

use lode_js::dom::fetch::{
    MAX_SOCKET_MESSAGE_BYTES, SocketData, SocketEvent, SocketTask, SourceError,
};
use lode_net::{
    CredentialsMode, Destination, FetchRequest, Initiator, Origin, RequestMode, Url, Verdict,
    policy::check_request,
    websocket::{self, Socket, SocketMessage},
};

use super::ScriptFetch;
use crate::{ResourceDecision, ResourceRequest, net::WakeHub};

/// Connections of one page, its frames included, that are open at a time.
const MAX_OPEN: usize = 32;
/// Connections one document opens in all.
const MAX_OPENED: u64 = 256;
/// Connections of one document whose end script has not seen, the refused ones included.
const MAX_LISTED: usize = 1024;
/// Bytes one document may have waiting to be sent, all its connections together.
const MAX_BUFFERED: usize = 16 * 1024 * 1024;
/// What a message counts for on top of its bytes, so that empty ones add up.
const MESSAGE_COST: usize = websocket::MESSAGE_COST;

/// A place among the [`MAX_OPEN`].
struct Place(Arc<WakeHub>);

impl Place {
    fn take(hub: &Arc<WakeHub>) -> Option<Place> {
        let count: &AtomicUsize = &hub.sockets;
        let free = |n| (n < MAX_OPEN).then_some(n + 1);
        count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, free)
            .ok()?;
        Some(Place(hub.clone()))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.sockets.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Default)]
struct Inbox(Mutex<VecDeque<websocket::SocketEvent>>);

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, VecDeque<websocket::SocketEvent>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

struct Connection {
    id: u64,
    /// `None` once the page gave it up or it never began: it has only its end left.
    link: Option<(Box<dyn Socket>, Place)>,
    inbox: Arc<Inbox>,
    /// The sizes of messages on their way out.
    unsent: VecDeque<usize>,
    /// Its worker has no room for its events.
    held: bool,
}

impl Connection {
    fn cost(&self) -> usize {
        self.unsent.iter().map(|n| n + MESSAGE_COST).sum()
    }

    fn fail(&mut self) {
        self.link = None;
        let mut inbox = self.inbox.lock();
        inbox.clear();
        inbox.push_back(websocket::SocketEvent::failed());
    }

    fn next(&mut self) -> Option<SocketEvent> {
        use websocket::SocketEvent as Event;
        if self.held {
            return None;
        }
        let event = self.inbox.lock().pop_front()?;
        Some(match event {
            Event::Opened { protocol, .. } => SocketEvent::Open { protocol },
            Event::Message(message) => {
                if let Some((socket, _)) = &self.link {
                    socket.taken(message.cost());
                }
                SocketEvent::Message(match message {
                    SocketMessage::Text(t) => SocketData::Text(t),
                    SocketMessage::Binary(b) => SocketData::Binary(b),
                })
            }
            Event::Sent(n) => {
                self.unsent.pop_front();
                SocketEvent::Sent(n)
            }
            Event::Closed {
                code,
                reason,
                clean,
            } => SocketEvent::Closed {
                code,
                reason,
                clean,
            },
        })
    }
}

#[derive(Default)]
pub(super) struct Sockets {
    list: VecDeque<Connection>,
    opened: u64,
}

impl Sockets {
    fn find(&mut self, id: u64) -> Option<&mut Connection> {
        self.list.iter_mut().find(|c| c.id == id)
    }

    pub(super) fn has_ready(&self) -> bool {
        self.list
            .iter()
            .any(|c| !c.held && !c.inbox.lock().is_empty())
    }

    pub(super) fn hold(&mut self, id: u64, on: bool) {
        if let Some(connection) = self.find(id) {
            connection.held = on;
        }
    }

    pub(super) fn send(&mut self, id: u64, data: SocketData) {
        let cost = data.len() + MESSAGE_COST;
        let full = self.list.iter().map(Connection::cost).sum::<usize>() + cost > MAX_BUFFERED;
        let Some(connection) = self.find(id) else {
            return;
        };
        if full || data.len() > MAX_SOCKET_MESSAGE_BYTES {
            connection.fail();
        } else if let Some((socket, _)) = &connection.link {
            connection.unsent.push_back(data.len());
            socket.send(match data {
                SocketData::Text(t) => SocketMessage::Text(t),
                SocketData::Binary(b) => SocketMessage::Binary(b),
            });
        }
    }

    pub(super) fn close(&mut self, id: u64, code: Option<(u16, String)>) {
        if let Some(connection) = self.find(id)
            && let Some((socket, _)) = &connection.link
        {
            socket.close(code);
        }
    }

    pub(super) fn fail(&mut self, id: u64) {
        if let Some(connection) = self.find(id) {
            connection.fail();
        }
    }

    pub(super) fn stop(&mut self) {
        self.list.iter_mut().for_each(Connection::fail);
    }
}

impl ScriptFetch {
    pub(super) fn wake_sockets(&self) {
        if self.sockets.borrow().has_ready() {
            self.hub.wake();
        }
    }

    pub(super) fn start_socket(
        &self,
        source: &Url,
        url: Url,
        protocols: &[String],
    ) -> Result<u64, SourceError> {
        let id = self.sockets.borrow().opened;
        if self.sockets.borrow().list.len() >= MAX_LISTED {
            return Err(SourceError::Quota);
        }
        let mut connection = Connection {
            id,
            link: None,
            inbox: Arc::default(),
            unsent: VecDeque::new(),
            held: false,
        };
        if id < MAX_OPENED {
            connection.link = self.link(source, &url, protocols, &connection.inbox);
        }
        if connection.link.is_none() {
            connection.fail();
        }
        let mut sockets = self.sockets.borrow_mut();
        sockets.opened += 1;
        sockets.list.push_back(connection);
        drop(sockets);
        self.wake_sockets();
        Ok(id)
    }

    fn link(
        &self,
        source: &Url,
        url: &Url,
        protocols: &[String],
        inbox: &Arc<Inbox>,
    ) -> Option<(Box<dyn Socket>, Place)> {
        let client = self.client.as_ref()?;
        let target = websocket::request_url(url)?;
        if !client.origin.same_origin(&Origin::of(source))
            || !super::valid_url(&target)
            || !websocket::valid_protocols(protocols)
            || check_request(&target, Destination::Connect, Initiator::Document(source))
                != Verdict::Allow
        {
            return None;
        }
        let (csp, _) = self.policy.borrow().clone();
        let allowed = client.reports.observe(
            Destination::Connect,
            url,
            source,
            false,
            csp.allows_url(Destination::Connect, &target, source, false),
            || csp.refused_url(Destination::Connect, &target, source, false),
        ) && client.policy.as_ref().is_none_or(|policy| {
            policy.resource_request(&ResourceRequest {
                destination: Destination::Connect,
                url: url.clone(),
                document_url: source.clone(),
                initiator: client.origin.clone(),
                redirected: false,
                mode: RequestMode::WebSocket,
            }) == ResourceDecision::Allow
        });
        if !allowed {
            return None;
        }
        let place = Place::take(&self.hub)?;
        let mut req = FetchRequest::new(target, Destination::Connect);
        req.mode = RequestMode::WebSocket;
        req.credentials = CredentialsMode::Include;
        req.initiator = Some(client.origin.clone());
        req.top_level_url = Some(client.top_level.clone().unwrap_or_else(|| source.clone()));
        let (inbox, hub) = (inbox.clone(), self.hub.clone());
        let sink = Box::new(move |event| {
            inbox.lock().push_back(event);
            hub.wake();
        });
        let socket = client.fetcher.open_socket(&req, protocols, sink)?;
        Some((socket, place))
    }

    /// One notification, from each connection in turn.
    pub(crate) fn next_socket(&self) -> Option<SocketTask> {
        let mut sockets = self.sockets.borrow_mut();
        for _ in 0..sockets.list.len() {
            let mut connection = sockets.list.pop_front()?;
            let event = connection.next();
            let id = connection.id;
            if !matches!(event, Some(SocketEvent::Closed { .. })) {
                sockets.list.push_back(connection);
            }
            if let Some(event) = event {
                return Some(SocketTask { id, event });
            }
        }
        None
    }
}
