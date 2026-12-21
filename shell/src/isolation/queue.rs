//! One bounded queue per tab. Keep the final position and size in each
//! contiguous run. A key, click, wheel, leave or host command is a barrier.
use super::Command;
use lode_ipc::{Input, Message};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const CAPACITY: usize = 64;

/// Only the window owns a sender. Dropping it closes the consumer even
/// if thread startup or a window callback exits unexpectedly.
pub(super) struct SyncSender<T>(Arc<Queue<T>>);

pub(super) fn channel() -> (SyncSender<Command>, Arc<Queue<Command>>) {
    let queue = Arc::new(Queue::default());
    (SyncSender(queue.clone()), queue)
}

impl SyncSender<Command> {
    pub(super) fn push(&self, command: Command) -> bool {
        self.0.push(command)
    }
}

impl<T> Drop for SyncSender<T> {
    fn drop(&mut self) {
        self.0.close();
    }
}

pub(super) struct Queue<T> {
    pending: Mutex<VecDeque<T>>,
    available: Condvar,
    closed: AtomicBool,
}

fn supersedes(new: &Command, last: &Command) -> bool {
    matches!(
        (new, last),
        (
            Command::Pointer(Input::Move(..)),
            Command::Pointer(Input::Move(..))
        ) | (
            Command::Send(Message::Resize(_)),
            Command::Send(Message::Resize(_))
        )
    )
}

pub(super) fn may_batch(c: &Command) -> bool {
    match c {
        Command::Pointer(Input::Move(..)) | Command::Send(Message::Input(Input::Text(_))) => true,
        Command::Send(Message::Input(Input::Key { key, .. })) => key != "Enter",
        _ => false,
    }
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            pending: Mutex::default(),
            available: Condvar::new(),
            closed: AtomicBool::new(false),
        }
    }
}

impl Queue<Command> {
    /// Never wait for new work. Only defer a bitmap if the next input
    /// already exists and does not depend on freshly painted surfaces.
    pub(super) fn next_input(&self) -> Option<Command> {
        let mut pending = self.pending.lock().unwrap();
        if pending.front().is_some_and(may_batch) {
            pending.pop_front()
        } else {
            None
        }
    }

    pub(super) fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    // The guard never covers rendering, IPC or an event-loop callback.
    fn push(&self, command: Command) -> bool {
        let mut pending = self.pending.lock().unwrap();
        if self.closed() {
            return false;
        }
        if let Some(tail) = pending.back_mut()
            && supersedes(&command, tail)
        {
            *tail = command;
            return true;
        }
        if pending.len() == CAPACITY {
            return false;
        }
        pending.push_back(command);
        self.available.notify_one();
        true
    }

    /// A live tab ticks on timeout. A stopped one sleeps until a host
    /// command or shutdown. The single consumer always drops the guard
    /// before executing the returned command.
    pub(super) fn next(&self, interval: Option<Duration>) -> Option<Command> {
        let pending = self.pending.lock().unwrap();
        let idle = |q: &mut VecDeque<Command>| q.is_empty() && !self.closed();
        let mut pending = match interval {
            None => self.available.wait_while(pending, idle).unwrap(),
            Some(wait) => {
                self.available
                    .wait_timeout_while(pending, wait, idle)
                    .unwrap()
                    .0
            }
        };
        if self.closed() {
            return None;
        }
        pending
            .pop_front()
            .or_else(|| interval.map(|_| Command::Send(Message::Tick)))
    }
}

impl<T> Queue<T> {
    fn close(&self) {
        let mut pending = self.pending.lock().unwrap();
        self.closed.store(true, Ordering::Release);
        pending.clear();
        self.available.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_ipc::Size;
    fn motion(x: f32) -> Command {
        Command::Pointer(Input::Move(x, 0.))
    }
    fn resize(width: u32) -> Command {
        Command::Send(Message::Resize(Size {
            width,
            height: 100,
            scale: 1.,
        }))
    }
    #[test]
    fn bursts_keep_latest_samples_but_never_cross_input_boundaries() {
        let queue = Queue::default();
        for n in 0..1000 {
            assert!(queue.push(motion(n as f32)));
        }
        assert!(queue.push(Command::Pointer(Input::Button {
            down: true,
            x: 999.,
            y: 0.,
            button: 0,
            modifiers: 0,
        })));
        assert!(queue.push(motion(10.)));
        assert!(queue.push(resize(111)));
        assert!(queue.push(resize(222)));
        assert!(queue.push(motion(20.)));
        assert!(queue.push(Command::Send(Message::Input(Input::Text("x".into())))));
        assert!(queue.push(motion(30.)));
        let next = || queue.next(Some(Duration::ZERO)).unwrap();
        assert!(matches!(next(), Command::Pointer(Input::Move(999., _))));
        assert!(matches!(
            next(),
            Command::Pointer(Input::Button { down: true, .. })
        ));
        assert!(matches!(next(), Command::Pointer(Input::Move(10., _))));
        assert!(matches!(
            next(),
            Command::Send(Message::Resize(Size { width: 222, .. }))
        ));
        assert!(matches!(next(), Command::Pointer(Input::Move(20., _))));
        assert!(matches!(next(),Command::Send(Message::Input(Input::Text(s))) if s=="x"));
        assert!(matches!(next(), Command::Pointer(Input::Move(30., _))));
        assert!(matches!(next(), Command::Send(Message::Tick)));
    }
    #[test]
    fn a_full_queue_still_updates_its_tail_and_close_discards_everything() {
        let q = Queue::default();
        for _ in 1..CAPACITY {
            assert!(q.push(Command::Refresh));
        }
        assert!(q.push(motion(1.)));
        assert!(q.push(motion(2.)));
        assert!(!q.push(Command::Reload));
        assert_eq!(q.pending.lock().unwrap().len(), CAPACITY);
        q.close();
        assert!(q.next(None).is_none());
        assert!(!q.push(Command::Refresh));
    }
    #[test]
    fn batching_stops_before_a_click_or_navigation() {
        let q = Queue::default();
        for barrier in [
            Command::Pointer(Input::Button {
                x: 2.,
                y: 1.,
                down: false,
                button: 0,
                modifiers: 0,
            }),
            Command::Send(Message::Input(Input::Key {
                key: "Enter".into(),
                pressed: true,
                modifiers: 0,
            })),
            Command::Reload,
            Command::Refresh,
        ] {
            assert!(q.push(motion(10.)));
            assert!(q.push(barrier));
            assert!(q.next_input().is_some());
            assert!(q.next_input().is_none());
            assert!(q.next(Some(Duration::ZERO)).is_some());
        }
    }
    #[test]
    fn dropping_the_only_sender_disconnects_the_worker() {
        let (sender, queue) = channel();
        assert!(sender.push(motion(10.)));
        drop(sender);
        assert!(queue.next(None).is_none());
    }
    #[test]
    fn closing_wakes_a_stopped_worker() {
        let q = Queue::default();
        std::thread::scope(|s| {
            let worker = s.spawn(|| assert!(q.next(None).is_none()));
            q.close();
            worker.join().unwrap();
        });
    }
}
