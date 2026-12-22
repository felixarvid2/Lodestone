//! Subresources of other origins: a network service of their own beside the page's, so the
//! answers of strangers are never parsed next to the page's cookies. Requests run in parallel
//! and nothing here blocks, so a slow server delays only what it serves.
use super::super::network;
use super::process;
use lode_ipc::{MAX_FOREIGN, Message, receive, send};
use lodestone::Url;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

/// The service ends a request much earlier (`service::FOREIGN_TIMEOUT`), so past this it hangs.
const TIMEOUT: Duration = Duration::from_secs(30);
const GRACE: Duration = Duration::from_millis(100);
/// Per document process, like the limit on requests to the page's own origin.
const MAX_REQUESTS: usize = 1024;
const MAX_STARTS: usize = 3;

type Packet = (Message, Vec<u8>);
struct Service {
    child: std::process::Child,
    commands: SyncSender<Message>,
    replies: Receiver<Packet>,
}
impl Service {
    fn spawn(executable: &Path, root: &Url) -> io::Result<Self> {
        let origin = root.origin().ascii_serialization();
        let args = ["--foreign-service", "--allow-network", &origin];
        let mut child = process::command(executable, &args).spawn()?;
        let mut input = child.stdout.take().unwrap();
        let mut output = child.stdin.take().unwrap();
        // The service always reads, so this never fills up with at most `MAX_FOREIGN` waiting.
        let (commands, queue) = mpsc::sync_channel::<Message>(MAX_FOREIGN);
        // One finished answer waits here. The rest wait in the service, which has a fixed
        // number of threads, so unread bodies cannot pile up in this process.
        let (tx, replies) = mpsc::sync_channel(1);
        let service = Self {
            child,
            commands,
            replies,
        };
        std::thread::Builder::new()
            .name("lode-foreign-out".into())
            .spawn(move || {
                while let Ok(message) = queue.recv() {
                    if send(&mut output, &message, &[]).is_err() {
                        break;
                    }
                }
            })?;
        std::thread::Builder::new()
            .name("lode-foreign-in".into())
            .spawn(move || {
                while let Ok(packet) = receive(&mut input) {
                    if tx.send(packet).is_err() {
                        break;
                    }
                }
            })?;
        Ok(service)
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Waiting {
    /// The renderer's number for it.
    id: u32,
    until: Instant,
}

#[derive(Default)]
pub(super) struct Foreign {
    service: Option<Service>,
    starts: usize,
    requests: usize,
    /// By this side's number, which is never used twice.
    waiting: BTreeMap<u32, Waiting>,
    refused: Vec<u32>,
}
fn refusal(id: u32) -> Packet {
    (Message::Fetched { id, response: None }, vec![])
}
impl Foreign {
    /// Passes a checked request on. The answer is `Queued` or a refusal.
    pub(super) fn ask(&mut self, executable: &Path, root: &Url, message: Message) -> Packet {
        let allowed = network::foreign(root, &message).is_some();
        let Message::Foreign {
            id,
            url,
            kind,
            head,
            headers,
            sender,
        } = message
        else {
            return (Message::Refused, vec![]);
        };
        if !allowed
            || self.requests == MAX_REQUESTS
            || self.waiting.len() + self.refused.len() >= MAX_FOREIGN
        {
            return refusal(id);
        }
        if self.service.is_none() {
            if self.starts == MAX_STARTS {
                return refusal(id);
            }
            self.starts += 1;
            self.service = Service::spawn(executable, root).ok();
        }
        self.requests += 1;
        let number = self.requests as u32;
        let message = Message::Foreign {
            id: number,
            url,
            kind,
            head,
            headers,
            sender,
        };
        if !(self.service.as_ref()).is_some_and(|s| s.commands.try_send(message).is_ok()) {
            self.fail();
            return refusal(id);
        }
        let until = Instant::now() + TIMEOUT;
        self.waiting.insert(number, Waiting { id, until });
        (Message::Queued, vec![])
    }

    pub(super) fn refuse(&self, message: Message) -> Packet {
        match message {
            Message::Foreign { id, .. } => refusal(id),
            _ => (Message::Refused, vec![]),
        }
    }

    /// One finished request, waiting for it up to `wait`. `Queued` when there is none.
    pub(super) fn poll(&mut self, wait: Duration) -> Packet {
        let end = Instant::now() + wait;
        loop {
            if let Some(id) = self.refused.pop() {
                return refusal(id);
            }
            let Some(service) = &self.service else {
                return (Message::Queued, vec![]);
            };
            let now = Instant::now();
            // A tab in the background asks for nothing. Its answers may be old but are ready.
            let stuck = self.waiting.values().any(|w| w.until <= now);
            let left = end.saturating_duration_since(now);
            let left = if stuck { left.max(GRACE) } else { left };
            match service.replies.recv_timeout(left) {
                Ok((Message::Fetched { id, response }, body)) => {
                    // Unknown when the page has given up on it.
                    if let Some(w) = self.waiting.remove(&id) {
                        return (Message::Fetched { id: w.id, response }, body);
                    }
                }
                Err(RecvTimeoutError::Timeout) if !stuck => return (Message::Queued, vec![]),
                Ok(_) | Err(_) => self.fail(),
            }
        }
    }

    /// Refuses everything that waits: the service died, or the page has waited long enough.
    pub(super) fn give_up(&mut self) {
        let waiting = std::mem::take(&mut self.waiting);
        self.refused.extend(waiting.into_values().map(|w| w.id));
    }
    fn fail(&mut self) {
        self.service = None;
        self.give_up();
    }
}

#[test]
fn a_service_that_dies_refuses_what_waits_and_is_started_a_few_times_only() {
    let root = Url::parse("https://a.example/").unwrap();
    let mut foreign = Foreign::default();
    // The test harness ends at once: it does not know the arguments of a service.
    let program = std::env::current_exe().unwrap();
    let ask = |foreign: &mut Foreign, id| {
        let message = Message::Foreign {
            id,
            url: "https://b.example/".into(),
            kind: lode_ipc::Kind::Image,
            head: false,
            headers: vec![],
            sender: lode_ipc::Sender::Unnamed,
        };
        foreign.ask(&program, &root, message).0
    };
    for id in 0..MAX_STARTS as u32 {
        assert_eq!(ask(&mut foreign, id), Message::Queued);
        assert_eq!(foreign.poll(Duration::from_secs(5)), refusal(id));
        assert_eq!(foreign.poll(Duration::ZERO).0, Message::Queued);
    }
    assert_eq!(ask(&mut foreign, 9), refusal(9).0);
}
