//! The requests of one renderer, in two network services: one for the page's own origin and one
//! for all others, so the answers of strangers are never parsed next to the page's cookies.
//! Requests run in parallel and nothing here blocks, so a slow server delays only what it serves.
//! The broker checks a request before it comes here and an answer before the renderer gets it.
use super::super::network::{FOREIGN_TIMEOUT, OWN_TIMEOUT};
use super::process;
use lode_ipc::{MAX_WAITING, Message, Method, receive, send};
use lode_net::CookieJar;
use lodestone::Url;
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

/// A service ends every request in time. One that is silent for this much longer hangs.
const SLACK: Duration = Duration::from_secs(20);
const GRACE: Duration = Duration::from_millis(100);
/// Per document process and service.
const MAX_REQUESTS: usize = 1024;
/// Requests that nobody waits for but that have not ended.
const MAX_ASIDE: usize = 64;
/// All of them, with those for the page itself, which a full queue must not refuse.
const MAX_ALL: usize = MAX_WAITING + MAX_ASIDE + 32;
/// How long a request that changes something on the server may take after its page is gone.
const FAREWELL: Duration = Duration::from_secs(30);
/// Renderers whose last requests are awaited at the same time.
const MAX_FAREWELLS: usize = 8;
const MAX_STARTS: usize = 3;

pub(super) type Packet = (Message, Vec<u8>);
/// From the reader of one start of one service. `None` when that service is gone.
type Reply = (Lane, usize, Option<Packet>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Own,
    Foreign,
}

struct Service {
    child: std::process::Child,
    commands: SyncSender<Packet>,
}
impl Service {
    fn spawn(
        executable: &std::path::Path,
        args: &[String],
        replies: SyncSender<Reply>,
        (lane, start): (Lane, usize),
    ) -> io::Result<Self> {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut child = process::command(executable, &args).spawn()?;
        let mut input = child.stdout.take().unwrap();
        let mut output = child.stdin.take().unwrap();
        // The service always reads, so this does not fill up: each request is cancelled once.
        let (commands, queue) = mpsc::sync_channel::<Packet>(2 * MAX_ALL);
        let service = Self { child, commands };
        let refuse = replies.clone();
        std::thread::Builder::new()
            .name("lode-net-out".into())
            .spawn(move || {
                while let Ok((message, body)) = queue.recv() {
                    let id = match &message {
                        Message::Fetch { id, .. } | Message::Foreign { id, .. } => Some(*id),
                        _ => None,
                    };
                    match (send(&mut output, &message, &body), id) {
                        (Ok(()), _) => {}
                        // Its headers and cookies do not fit in a packet. Nothing was written.
                        (Err(e), Some(id)) if e.kind() == io::ErrorKind::InvalidData => {
                            if refuse.send((lane, start, Some(refusal(id)))).is_err() {
                                break;
                            }
                        }
                        (Err(_), _) => break,
                    }
                }
            })?;
        std::thread::Builder::new()
            .name("lode-net-in".into())
            .spawn(move || {
                loop {
                    let packet = receive(&mut input).ok();
                    let last = packet.is_none();
                    if replies.send((lane, start, packet)).is_err() || last {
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

struct Server {
    args: Vec<String>,
    /// Without an answer for this long, while something waits, it hangs.
    patience: Duration,
    service: Option<Service>,
    starts: usize,
    requests: usize,
    until: Instant,
}
impl Server {
    fn new(args: Vec<String>, timeout: Duration) -> Self {
        Self {
            args,
            patience: timeout + SLACK,
            service: None,
            starts: 0,
            requests: 0,
            until: Instant::now(),
        }
    }
}

/// What the broker must know of a request to the page's own origin when its answer comes.
pub(super) struct Own {
    pub(super) target: Url,
    pub(super) method: Method,
    /// Cookies went along and may be stored.
    pub(super) credentials: bool,
    /// It led here from another site.
    pub(super) entry: bool,
    /// The number of a request for the page itself.
    pub(super) document: Option<usize>,
}
struct Waiting {
    /// The renderer's number for it, `None` once the renderer was refused an answer.
    id: Option<u32>,
    lane: Lane,
    own: Option<Own>,
}
pub(super) struct Done {
    pub(super) id: Option<u32>,
    pub(super) response: Option<(u16, Vec<(String, String)>)>,
    pub(super) body: Vec<u8>,
    pub(super) own: Option<Own>,
}

impl Done {
    /// Removes the cookies from the answer, for the renderer must not see them, and stores them
    /// when the request had credentials.
    pub(super) fn keep_cookies(&mut self, jar: Option<&CookieJar>) {
        let Some((_, headers)) = &mut self.response else {
            return;
        };
        let set: Vec<String> = headers
            .extract_if(.., |(n, _)| n.eq_ignore_ascii_case("set-cookie"))
            .map(|(_, v)| v)
            .collect();
        if let (Some(jar), Some(own)) = (jar, &self.own)
            && own.credentials
        {
            jar.store_response(&own.target, &set);
        }
    }
}

pub(super) struct Requests {
    executable: PathBuf,
    own: Server,
    foreign: Server,
    /// One finished answer waits here. The rest wait in the services, which have a fixed number
    /// of threads, so unread bodies cannot pile up in this process.
    replies: Receiver<Reply>,
    sender: SyncSender<Reply>,
    last: u32,
    /// By this side's number, which is never used twice.
    waiting: BTreeMap<u32, Waiting>,
    refused: Vec<u32>,
}
pub(super) fn refusal(id: u32) -> Packet {
    (Message::Fetched { id, response: None }, vec![])
}
impl Requests {
    /// `own`: the arguments of the service for the page's origin, `root`.
    pub(super) fn new(executable: PathBuf, root: &Url, own: Vec<String>) -> Self {
        let origin = root.origin().ascii_serialization();
        let foreign = ["--foreign-service", "--allow-network", &origin].map(str::to_owned);
        let (sender, replies) = mpsc::sync_channel(1);
        Self {
            executable,
            own: Server::new(own, OWN_TIMEOUT),
            foreign: Server::new(foreign.into(), FOREIGN_TIMEOUT),
            replies,
            sender,
            last: 0,
            waiting: BTreeMap::new(),
            refused: vec![],
        }
    }
    fn server(&mut self, lane: Lane) -> &mut Server {
        match lane {
            Lane::Own => &mut self.own,
            Lane::Foreign => &mut self.foreign,
        }
    }

    /// Passes on a request that the broker has checked. The answer is `Queued` or a refusal.
    pub(super) fn ask(&mut self, mut message: Message, body: Vec<u8>, own: Option<Own>) -> Packet {
        let lane = match &message {
            Message::Fetch { .. } if own.is_some() => Lane::Own,
            Message::Foreign { .. } if own.is_none() => Lane::Foreign,
            _ => return (Message::Refused, vec![]),
        };
        let number = self.last + 1;
        let (Message::Fetch { id, .. } | Message::Foreign { id, .. }) = &mut message else {
            return (Message::Refused, vec![]);
        };
        let id = std::mem::replace(id, number);
        let aside = self.waiting.values().filter(|w| w.id.is_none()).count();
        let full = if own.as_ref().is_some_and(|o| o.document.is_some()) {
            self.waiting.len() + self.refused.len() >= MAX_ALL
        } else {
            self.waiting.len() - aside + self.refused.len() >= MAX_WAITING || aside >= MAX_ASIDE
        };
        if full || self.server(lane).requests == MAX_REQUESTS {
            return refusal(id);
        }
        if self.server(lane).service.is_none() && !self.start(lane) {
            return refusal(id);
        }
        self.last = number;
        let idle = !self.waiting.values().any(|w| w.lane == lane);
        let server = self.server(lane);
        server.requests += 1;
        if idle {
            server.until = Instant::now() + server.patience;
        }
        let sent =
            (server.service.as_ref()).is_some_and(|s| s.commands.try_send((message, body)).is_ok());
        if !sent {
            self.fail(lane);
            return refusal(id);
        }
        let id = Some(id);
        self.waiting.insert(number, Waiting { id, lane, own });
        (Message::Queued, vec![])
    }
    fn start(&mut self, lane: Lane) -> bool {
        let (executable, replies) = (self.executable.clone(), self.sender.clone());
        let server = self.server(lane);
        if server.starts == MAX_STARTS {
            return false;
        }
        server.starts += 1;
        let start = (lane, server.starts);
        server.service = Service::spawn(&executable, &server.args, replies, start).ok();
        server.service.is_some()
    }

    /// One finished request, waiting for it up to `wait`.
    pub(super) fn poll(&mut self, wait: Duration) -> Option<Done> {
        let end = Instant::now() + wait;
        loop {
            if let Some(id) = self.refused.pop() {
                return Some(Done {
                    id: Some(id),
                    response: None,
                    body: vec![],
                    own: None,
                });
            }
            if self.waiting.is_empty() {
                return None;
            }
            let now = Instant::now();
            // A tab in the background asks for nothing. Its answers may be old but are ready.
            let stuck = [Lane::Own, Lane::Foreign].into_iter().find(|&lane| {
                self.server(lane).until <= now && self.waiting.values().any(|w| w.lane == lane)
            });
            let left = end.saturating_duration_since(now);
            let left = if stuck.is_some() {
                left.max(GRACE)
            } else {
                left
            };
            match (self.replies.recv_timeout(left), stuck) {
                (Ok((lane, start, packet)), _) => {
                    let server = self.server(lane);
                    if start != server.starts || server.service.is_none() {
                        continue; // From one that was given up.
                    }
                    server.until = Instant::now() + server.patience;
                    let Some((Message::Fetched { id, response }, body)) = packet else {
                        self.fail(lane);
                        continue;
                    };
                    match self.waiting.remove(&id) {
                        Some(w) if w.lane == lane => {
                            return Some(Done {
                                id: w.id,
                                response,
                                body,
                                own: w.own,
                            });
                        }
                        other => {
                            self.waiting.extend(other.map(|w| (id, w)));
                            self.fail(lane);
                        }
                    }
                }
                (Err(_), None) => return None,
                (Err(_), Some(lane)) => self.fail(lane),
            }
        }
    }

    /// Whether the renderer waits for the page itself.
    pub(super) fn loading(&self) -> bool {
        (self.waiting.values())
            .any(|w| w.id.is_some() && w.own.as_ref().is_some_and(|o| o.document.is_some()))
    }
    /// The renderer no longer waits for this one. It leaves its place to another.
    pub(super) fn cancel(&mut self, id: u32) {
        let found = self.waiting.iter_mut().find(|(_, w)| w.id == Some(id));
        let Some((&number, waiting)) = found else {
            return;
        };
        waiting.id = None;
        let lane = waiting.lane;
        let message = (Message::Cancel { id: number }, vec![]);
        let sent = (self.server(lane).service.as_ref())
            .is_some_and(|s| s.commands.try_send(message).is_ok());
        if !sent {
            self.fail(lane);
        }
    }
    /// Refuses everything that waits, as the page has waited long enough.
    pub(super) fn give_up(&mut self) {
        let ids: Vec<u32> = self.waiting.values().filter_map(|w| w.id).collect();
        for &id in &ids {
            self.cancel(id);
        }
        // Without those that `cancel` refused, as their service is gone.
        self.refused.extend(ids);
        self.refused.sort_unstable();
        self.refused.dedup();
    }
    /// The page is gone. What it sent to change something on its server, such as a logout, may
    /// end, and its cookies are kept.
    pub(super) fn finish(mut self, jar: CookieJar) {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        fn counts(w: &Waiting) -> bool {
            (w.own.as_ref())
                .is_some_and(|o| o.credentials && !matches!(o.method, Method::Get | Method::Head))
        }
        self.fail(Lane::Foreign);
        if !self.waiting.values().any(counts) {
            return;
        }
        // The others give their places to these.
        let others = self.waiting.values().filter(|w| !counts(w));
        for id in others.filter_map(|w| w.id).collect::<Vec<_>>() {
            self.cancel(id);
        }
        if RUNNING.fetch_add(1, Ordering::Relaxed) >= MAX_FAREWELLS {
            RUNNING.fetch_sub(1, Ordering::Relaxed);
            return;
        }
        let work = move || {
            self.refused.clear();
            let end = Instant::now() + FAREWELL;
            while self.waiting.values().any(counts)
                && let Some(mut done) = self.poll(end.saturating_duration_since(Instant::now()))
            {
                done.keep_cookies(Some(&jar));
            }
            RUNNING.fetch_sub(1, Ordering::Relaxed);
        };
        let thread = std::thread::Builder::new().name("lode-net-late".into());
        if thread.spawn(work).is_err() {
            RUNNING.fetch_sub(1, Ordering::Relaxed);
        }
    }
    /// The service died or misbehaves.
    fn fail(&mut self, lane: Lane) {
        self.server(lane).service = None;
        let gone = self.waiting.extract_if(.., |_, w| w.lane == lane);
        self.refused.extend(gone.filter_map(|(_, w)| w.id));
    }
}

#[test]
fn a_service_that_dies_refuses_its_own_requests_and_is_started_a_few_times_only() {
    let root = Url::parse("https://a.example/").unwrap();
    // The test harness ends at once: it does not know the arguments of a service.
    let program = std::env::current_exe().unwrap();
    let mut requests = Requests::new(program, &root, vec!["--no-such-argument".into()]);
    let foreign = |id| Message::Foreign {
        id,
        url: "https://b.example/a.png".into(),
        kind: lode_ipc::Kind::Image,
        head: false,
        headers: vec![],
        sender: lode_ipc::Sender::Unnamed,
    };
    let own = |id| Message::Fetch {
        id,
        url: "https://a.example/a.png".into(),
        kind: lode_ipc::Kind::Image,
        method: Method::Get,
        headers: vec![],
        content_type: None,
        credentials: true,
        cookie: None,
    };
    let note = || Own {
        target: root.clone(),
        method: Method::Get,
        credentials: true,
        entry: false,
        document: None,
    };
    let wait = Duration::from_secs(10);
    for start in 1..=MAX_STARTS as u32 {
        assert_eq!(
            requests.ask(foreign(start), vec![], None).0,
            Message::Queued
        );
        let done = requests.poll(wait).unwrap();
        assert_eq!((done.id, done.response.is_none()), (Some(start), true));
    }
    assert_eq!(requests.ask(foreign(9), vec![], None), refusal(9));
    // The other service has its own starts. What was given up is not answered twice.
    assert_eq!(
        requests.ask(own(4), vec![], Some(note())).0,
        Message::Queued
    );
    requests.give_up();
    assert_eq!(requests.poll(wait).unwrap().id, Some(4));
    assert!(requests.poll(wait).is_none());
    // A request in the wrong lane goes nowhere.
    assert_eq!(requests.ask(own(5), vec![], None).0, Message::Refused);
}
