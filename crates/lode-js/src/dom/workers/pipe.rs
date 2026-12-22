//! A route is a capability for one generation of one document. The executor
//! holds only its pipe, never the owner's route table or a Boa handle.
use super::*;
use std::sync::{Condvar, Mutex, MutexGuard};

const MESSAGES: usize = 64;
const BYTES: usize = 1 << 20;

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
}

impl Drop for Slot {
    fn drop(&mut self) {
        lock(&self.0.0).live -= 1;
    }
}

/// Reserve before traversing getters. Reconcile the exact charge before
/// enqueueing. Neither clone nor callbacks run under the budget lock.
pub(super) struct Packet {
    budget: Budget,
    bytes: usize,
    pub data: Option<HistoryState>,
}

impl Drop for Packet {
    fn drop(&mut self) {
        let mut used = lock(&self.budget.0);
        used.messages -= 1;
        used.bytes -= self.bytes;
    }
}

impl Packet {
    fn copy(budget: &Budget, value: &JsValue, ctx: &mut Context) -> JsResult<Self> {
        let proto = web::exception_proto(ctx)?;
        let bytes = {
            let mut used = lock(&budget.0);
            if used.messages >= MESSAGES || used.bytes >= BYTES {
                drop(used);
                return Err(quota(&proto));
            }
            let bytes = (BYTES - used.bytes).min(super::super::navigation::MAX_STATE_BYTES);
            used.bytes += bytes;
            used.messages += 1;
            bytes
        };
        let mut packet = Self {
            budget: budget.clone(),
            bytes,
            data: None,
        };
        let graph = HistoryState::bounded_copy(value, &proto, ctx, &[], bytes)?;
        lock(&budget.0).bytes -= bytes - graph.charge();
        packet.bytes = graph.charge();
        packet.data = Some(graph);
        Ok(packet)
    }
}

#[derive(Default)]
struct Queues {
    inbox: VecDeque<Packet>,
    replies: VecDeque<Packet>,
    busy: bool,
    closing: bool,
    finished: bool,
    error: bool,
    cancelled: bool,
}

pub(super) struct Pipe {
    budget: Budget,
    wake: Arc<dyn Fn() + Send + Sync>,
    queue: Mutex<Queues>,
    ready: Condvar,
}

impl Pipe {
    pub(super) fn new(budget: Budget, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            budget,
            wake,
            queue: Mutex::new(Queues {
                busy: true,
                ..Default::default()
            }),
            ready: Condvar::new(),
        }
    }

    pub(super) fn pending(&self) -> bool {
        let q = lock(&self.queue);
        q.busy || q.closing || q.finished || !q.inbox.is_empty() || !q.replies.is_empty()
    }

    pub(super) fn post(
        &self,
        reply: bool,
        data: &JsValue,
        list: &JsValue,
        ctx: &mut Context,
    ) -> JsResult<()> {
        let proto = web::exception_proto(ctx)?;
        let transfer = Transferables::read_buffers(list, &proto, ctx)?;
        let packet = Packet::copy(&self.budget, data, ctx)?;
        transfer.check(&proto, ctx)?;
        transfer.detach(ctx)?;
        let mut q = lock(&self.queue);
        if q.cancelled || q.closing || q.finished {
            return Ok(());
        }
        if reply {
            q.replies.push_back(packet);
            drop(q);
            (self.wake)();
        } else {
            q.inbox.push_back(packet);
            self.ready.notify_one();
        }
        Ok(())
    }

    pub(super) fn take(&self, id: u32) -> Option<Delivery> {
        let mut q = lock(&self.queue);
        if let Some(packet) = q.replies.pop_front() {
            return Some(Delivery::Message(id, packet));
        }
        q.finished.then_some(Delivery::End(id, q.error))
    }

    pub(super) fn cancelled(&self) -> bool {
        lock(&self.queue).cancelled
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

    /// The executor sleeps without occupying the view's network pool.
    pub(super) fn receive(&self) -> Option<Packet> {
        let mut q = lock(&self.queue);
        q.busy = false;
        while !q.closing && q.inbox.is_empty() {
            q = self.ready.wait(q).unwrap_or_else(|e| e.into_inner());
        }
        let packet = q.inbox.pop_front()?;
        q.busy = true;
        Some(packet)
    }

    pub(super) fn finish(&self, error: bool) {
        let mut q = lock(&self.queue);
        q.inbox.clear();
        if q.cancelled {
            return;
        }
        if error {
            q.replies.clear()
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
            start: Some(("blob:old".into(), budget.reserve().unwrap())),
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
            queue.inbox.push_back(packet());
            queue.replies.push_back(packet());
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
