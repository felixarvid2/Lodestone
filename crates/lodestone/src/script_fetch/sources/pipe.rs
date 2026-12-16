//! Single worker to single page. Never block the page on an empty queue
//! or call the embedder with the queue locked. The terminal state has its
//! own slot so even a stalled consumer can drain the prefix and see failure.

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::Duration,
};

use lode_js::dom::fetch::SourceEvent;
use lode_net::{CancelToken, FetchError};

use crate::net::WakeHub;

const CAPACITY: usize = 4;
const STALL: Duration = Duration::from_secs(2);

pub(super) enum End {
    Closed,
    Retry { id: String, retry_ms: Option<u64> },
}

#[derive(Default)]
struct Queue {
    events: VecDeque<SourceEvent>,
    end: Option<End>,
}

pub(super) struct Pipe {
    hub: Arc<WakeHub>,
    pub cancel: CancelToken,
    queue: Mutex<Queue>,
    space: Condvar,
}

/// Held only on the page. Dropping it interrupts a full queue immediately,
/// and tells the transport to cancel even if the worker has not started yet.
pub(super) struct Reader(pub Arc<Pipe>);

impl Drop for Reader {
    fn drop(&mut self) {
        let _queue = self.0.lock();
        self.0.cancel.cancel();
        self.0.space.notify_one();
    }
}

impl Reader {
    pub fn ready(&self) -> bool {
        let q = self.0.lock();
        !q.events.is_empty() || q.end.is_some()
    }

    pub fn next(&self) -> Option<Result<SourceEvent, End>> {
        let mut q = self.0.lock();
        if let Some(event) = q.events.pop_front() {
            self.0.space.notify_one();
            Some(Ok(event))
        } else {
            q.end.take().map(Err)
        }
    }
}

impl Pipe {
    pub fn new(hub: Arc<WakeHub>) -> Arc<Self> {
        Arc::new(Self {
            hub,
            cancel: CancelToken::new(),
            queue: Mutex::default(),
            space: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn send(&self, event: SourceEvent) -> Result<(), FetchError> {
        let (mut q, _) = self
            .space
            .wait_timeout_while(self.lock(), STALL, |q| {
                q.events.len() >= CAPACITY && !self.cancel.is_cancelled()
            })
            .unwrap_or_else(|e| e.into_inner());
        if self.cancel.is_cancelled() || q.events.len() >= CAPACITY {
            return Err(FetchError::Cancelled);
        }
        q.events.push_back(event);
        drop(q);
        self.hub.wake();
        Ok(())
    }

    pub fn finish(&self, end: End) {
        if !self.cancel.is_cancelled() {
            self.lock().end = Some(end);
            self.hub.wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{NetState, WorkerPool};
    use std::{sync::mpsc, thread};

    fn full() -> (Arc<Pipe>, Reader) {
        let net = NetState::new(Arc::new(WorkerPool::new()), None, None);
        let pipe = Pipe::new(net.script_net().hub);
        for i in 0..CAPACITY {
            pipe.send(SourceEvent::Open {
                origin: i.to_string(),
            })
            .unwrap();
        }
        (pipe.clone(), Reader(pipe))
    }

    #[test]
    fn bounded_fifo_unblocks_on_drain_and_always_has_space_for_the_terminal_state() {
        let (pipe, reader) = full();
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            pipe.send(SourceEvent::Open {
                origin: CAPACITY.to_string(),
            })
            .unwrap();
            pipe.finish(End::Closed);
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(20)).is_err());
        assert_eq!(reader.0.lock().events.len(), CAPACITY);
        for i in 0..=CAPACITY {
            assert!(
                matches!(reader.next(),Some(Ok(SourceEvent::Open{origin})) if origin==i.to_string())
            );
            if i == 0 {
                rx.recv_timeout(STALL).unwrap();
            }
        }
        assert!(matches!(reader.next(), Some(Err(End::Closed))));
        assert!(!reader.ready());
        worker.join().unwrap();
    }

    #[test]
    fn dropping_the_page_wakes_a_blocked_producer() {
        let (pipe, reader) = full();
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            tx.send(pipe.send(SourceEvent::Closed)).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(20)).is_err());
        drop(reader);
        assert_eq!(
            rx.recv_timeout(STALL / 2).unwrap(),
            Err(FetchError::Cancelled)
        );
        worker.join().unwrap();
    }
}
