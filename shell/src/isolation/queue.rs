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
    /// Whether there is news for the tab's page.
    rung: AtomicBool,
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

/// Commands that can share a bitmap. A wheel is never dropped, merged
/// with another delta or batched across a change in input kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Batch {
    Input,
    Wheel,
}

pub(super) fn batch(c: &Command) -> Option<Batch> {
    match c {
        Command::ScrollLines(..) | Command::Pointer(Input::Wheel(..)) => Some(Batch::Wheel),
        Command::Pointer(Input::Move(..)) | Command::Send(Message::Input(Input::Text(_))) => {
            Some(Batch::Input)
        }
        Command::Send(Message::Input(Input::Key { key, .. })) if key != "Enter" => {
            Some(Batch::Input)
        }
        _ => None,
    }
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            pending: Mutex::default(),
            available: Condvar::new(),
            closed: AtomicBool::new(false),
            rung: AtomicBool::new(false),
        }
    }
}

impl Queue<Command> {
    /// Never wait for new work. Only defer a bitmap if the next input
    /// already exists and does not depend on freshly painted surfaces.
    pub(super) fn next_input(&self, kind: Batch) -> Option<Command> {
        let mut pending = self.pending.lock().unwrap();
        if pending.front().and_then(batch) == Some(kind) {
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

    /// A live tab ticks after `wait`, or already after `least` if there is news for it. A stopped
    /// one (`None`) sleeps until a host command or shutdown. The single consumer always drops the
    /// guard before executing the returned command.
    pub(super) fn next(&self, interval: Option<(Duration, Duration)>) -> Option<Command> {
        let mut pending = self.pending.lock().unwrap();
        let idle = |q: &mut VecDeque<Command>| q.is_empty() && !self.closed();
        let Some((least, wait)) = interval else {
            let mut pending = self.available.wait_while(pending, idle).unwrap();
            return pending.pop_front();
        };
        let quiet = |q: &mut VecDeque<Command>| idle(q) && !self.rung.load(Ordering::Relaxed);
        pending = (self.available.wait_timeout_while(pending, least, idle))
            .unwrap()
            .0;
        pending = (self.available)
            .wait_timeout_while(pending, wait.saturating_sub(least), quiet)
            .unwrap()
            .0;
        if self.closed() {
            return None;
        }
        pending.pop_front().or_else(|| {
            self.rung.store(false, Ordering::Relaxed);
            Some(Command::Send(Message::Tick))
        })
    }

    /// There is news for the page: ends the wait for the next tick.
    pub(super) fn ring(&self) {
        let _pending = self.pending.lock().unwrap();
        self.rung.store(true, Ordering::Relaxed);
        self.available.notify_one();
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
        let next = || queue.next(Some((Duration::ZERO, Duration::ZERO))).unwrap();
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
            assert!(q.next_input(Batch::Input).is_some());
            assert!(q.next_input(Batch::Input).is_none());
            assert!(q.next(Some((Duration::ZERO, Duration::ZERO))).is_some());
        }
    }
    #[test]
    fn line_and_pixel_wheels_are_fifo_and_stop_at_other_inputs() {
        let q = Queue::default();
        for event in [
            Command::ScrollLines(1., 2., 0., -1.),
            Command::Pointer(Input::Wheel(1., 2., 0., 3.)),
            Command::ScrollLines(1., 2., 0., 1.),
            motion(7.),
            Command::Reload,
        ] {
            assert!(q.push(event));
        }
        assert!(q.next_input(Batch::Input).is_none());
        let wheel = || q.next_input(Batch::Wheel);
        assert!(matches!(wheel(), Some(Command::ScrollLines(_, _, _, -1.))));
        assert!(matches!(
            wheel(),
            Some(Command::Pointer(Input::Wheel(_, _, _, 3.)))
        ));
        assert!(matches!(wheel(), Some(Command::ScrollLines(_, _, _, 1.))));
        assert!(wheel().is_none());
        assert!(q.next_input(Batch::Input).is_some());
        assert!(wheel().is_none());
        assert!(matches!(q.next(None), Some(Command::Reload)));
    }
    #[test]
    fn dropping_the_only_sender_disconnects_the_worker() {
        let (sender, queue) = channel();
        assert!(sender.push(motion(10.)));
        drop(sender);
        assert!(queue.next(None).is_none());
    }
    #[test]
    fn news_ends_the_wait_for_one_tick() {
        let q = Queue::default();
        q.ring();
        assert!(q.push(motion(1.)));
        let next = |least, wait| {
            let start = std::time::Instant::now();
            let interval = (Duration::from_millis(least), Duration::from_millis(wait));
            (q.next(Some(interval)).unwrap(), start.elapsed())
        };
        assert!(matches!(next(0, 0).0, Command::Pointer(_)));
        // It keeps for the next tick, which still comes no sooner than it may.
        let (tick, time) = next(20, 3_600_000);
        assert!(matches!(tick, Command::Send(Message::Tick)));
        assert!(time >= Duration::from_millis(20));
        let (tick, time) = next(0, 20);
        assert!(matches!(tick, Command::Send(Message::Tick)));
        assert!(time >= Duration::from_millis(20));
        std::thread::scope(|s| {
            s.spawn(|| q.ring());
            let (tick, _) = next(1, 3_600_000);
            assert!(matches!(tick, Command::Send(Message::Tick)));
        });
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
