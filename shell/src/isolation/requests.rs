//! The requests of one renderer, in up to three network services: one for the page's own origin, one
//! for requests with cookies to other origins of its site, and one for all others. So the answers of
//! strangers are never parsed next to the user's cookies.
//! Requests run in parallel and nothing here blocks, so a slow server delays only what it serves.
//! The broker checks a request before it comes here and an answer before the renderer gets it.
use super::super::network::{FOREIGN_TIMEOUT, OWN_TIMEOUT};
use super::process;
use lode_ipc::{MAX_WAITING, Message, Method, Socket, receive, send};
use lode_net::{AddressSpace, CookieJar, limits::MAX_PENDING_BODY_BYTES, websocket::MESSAGE_COST};
use lodestone::Url;
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::time::{Duration, Instant};

/// A service ends every request in time. One that is silent for this much longer hangs.
const SLACK: Duration = Duration::from_secs(20);
const GRACE: Duration = Duration::from_millis(100);
/// Per document process and service. A page may ask for as long as it is open: what runs and waits
/// at a time is bounded below, and this only ends the numbers.
pub(super) const MAX_REQUESTS: usize = 1 << 20;
/// Requests that nobody waits for but that have not ended.
const MAX_ASIDE: usize = 64;
/// All of them, with those for the page itself, which a full queue must not refuse.
const MAX_ALL: usize = MAX_WAITING + MAX_ASIDE + 32;
/// WebSockets of one renderer that are open at a time. The engine has the same bound for a page.
const MAX_SOCKETS: usize = 32;
/// What one renderer may have waiting to be sent on its WebSockets, as the engine counts it.
const MAX_UNSENT: usize = 16 << 20;
/// How long a request that changes something on the server may take after its page is gone.
const FAREWELL: Duration = Duration::from_secs(30);
/// Renderers whose last requests are awaited at the same time.
const MAX_FAREWELLS: usize = 8;
const MAX_STARTS: usize = 3;

pub(super) type Packet = (Message, Vec<u8>);
/// From the reader of one start of one service. `None` when that service is gone.
type Reply = (Lane, usize, Option<Packet>);
/// Called, from another thread, when an answer can be polled.
pub(super) type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Own,
    /// Another origin of the page's site, with cookies.
    Kin,
    Foreign,
}

struct Service {
    child: std::process::Child,
    commands: Sender<Packet>,
}
impl Service {
    fn spawn(
        executable: &std::path::Path,
        args: &[String],
        replies: SyncSender<Reply>,
        (lane, start): (Lane, usize),
        wake: Wake,
    ) -> io::Result<Self> {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut child = process::command(executable, &args).spawn()?;
        let mut input = child.stdout.take().unwrap();
        let mut output = child.stdin.take().unwrap();
        // The service always reads. What can be here has bounds of its own: the number of
        // requests, each cancelled once, and the unsent and unread bytes of the sockets.
        let (commands, queue) = mpsc::channel::<Packet>();
        let service = Self { child, commands };
        let refuse = replies.clone();
        std::thread::Builder::new()
            .name("lode-net-out".into())
            .spawn(move || {
                while let Ok((message, body)) = queue.recv() {
                    let no = match &message {
                        Message::Fetch { id, .. } | Message::Foreign { id, .. } => {
                            Some(refusal(*id))
                        }
                        Message::Socket {
                            id,
                            act: Socket::Open { .. },
                        } => Some(ended(*id)),
                        _ => None,
                    };
                    match (send(&mut output, &message, &body), no) {
                        (Ok(()), _) => {}
                        // Its headers and cookies do not fit in a packet. Nothing was written.
                        (Err(e), Some(no)) if e.kind() == io::ErrorKind::InvalidData => {
                            if refuse.send((lane, start, Some(no))).is_err() {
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
                    if replies.send((lane, start, packet)).is_err() {
                        break;
                    }
                    wake();
                    if last {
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
    /// One more from the second start on.
    again: Option<String>,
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
            again: None,
            patience: timeout + SLACK,
            service: None,
            starts: 0,
            requests: 0,
            until: Instant::now(),
        }
    }
}

/// What the broker must know of a request to the page's own origin, or with cookies to another of
/// its site, when its answer comes.
#[derive(Clone)]
pub(super) struct Own {
    pub(super) target: Url,
    pub(super) method: Method,
    /// Cookies went along and may be stored.
    pub(super) credentials: bool,
    /// It led here from another site.
    pub(super) entry: bool,
    /// The number of a request for the page itself.
    pub(super) document: Option<usize>,
    /// It sent the form of another origin that led here.
    pub(super) posted: bool,
    /// The page it named as the one that led here, if a redirect may name it to another origin.
    pub(super) from: Option<String>,
}
struct Waiting {
    /// The renderer's number for it, `None` once the renderer was refused an answer.
    id: Option<u32>,
    lane: Lane,
    own: Option<Own>,
    /// Bytes of its body, which this process or a service holds until it ends.
    body: usize,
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

/// A WebSocket that has not ended.
struct Line {
    /// The renderer's number for it.
    id: u32,
    lane: Lane,
    /// The URL of the handshake, when its cookies count.
    own: Option<Url>,
    /// What each message on its way out costs, oldest first.
    unsent: VecDeque<usize>,
    /// What the messages cost that the renderer has and its page has not taken.
    unread: usize,
    closing: bool,
}

/// What came in from a service.
pub(super) enum News {
    /// The beginning of the page, whose end is still to come.
    Begun(Done),
    Done(Done),
    /// For the renderer as it is.
    Socket(Packet),
}

pub(super) struct Requests {
    executable: PathBuf,
    wake: Wake,
    own: Server,
    kin: Server,
    foreign: Server,
    /// One finished answer waits here. The rest wait in the services, which have a fixed number
    /// of threads, so unread bodies cannot pile up in this process.
    replies: Receiver<Reply>,
    sender: SyncSender<Reply>,
    last: u32,
    /// By this side's number, which is never used twice.
    waiting: BTreeMap<u32, Waiting>,
    refused: Vec<u32>,
    /// Open WebSockets, by a number of the same kind.
    lines: BTreeMap<u32, Line>,
    /// The renderer's numbers of those that ended with their service.
    lost: Vec<u32>,
}
pub(super) fn refusal(id: u32) -> Packet {
    (Message::Fetched { id, response: None }, vec![])
}
/// The end of a WebSocket that was refused or failed.
pub(super) fn ended(id: u32) -> Packet {
    let act = Socket::failed();
    (Message::Socket { id, act }, vec![])
}
impl Requests {
    /// `own`: the arguments of the service for the page's origin, `root`.
    pub(super) fn new(executable: PathBuf, root: &Url, own: Vec<String>, wake: Wake) -> Self {
        let origin = root.origin().ascii_serialization();
        let other = |service: &str| {
            let args = [service, "--allow-network", &origin].map(str::to_owned);
            // Some ask the server first, which has the same time as the request itself.
            Server::new(args.into(), 2 * FOREIGN_TIMEOUT)
        };
        let (sender, replies) = mpsc::sync_channel(1);
        let mut own = Server::new(own, OWN_TIMEOUT);
        if AddressSpace::of_page(root) == AddressSpace::Public
            && !own.args.iter().any(|a| a == "--public")
        {
            own.again = Some("--public".into());
        }
        Self {
            executable,
            wake,
            own,
            kin: other("--kin-service"),
            foreign: other("--foreign-service"),
            replies,
            sender,
            last: 0,
            waiting: BTreeMap::new(),
            refused: vec![],
            lines: BTreeMap::new(),
            lost: vec![],
        }
    }
    fn server(&mut self, lane: Lane) -> &mut Server {
        match lane {
            Lane::Own => &mut self.own,
            Lane::Kin => &mut self.kin,
            Lane::Foreign => &mut self.foreign,
        }
    }

    /// Passes on a request that the broker has checked. The answer is `Queued` or a refusal.
    pub(super) fn ask(&mut self, mut message: Message, body: Vec<u8>, own: Option<Own>) -> Packet {
        let lane = match &message {
            Message::Fetch { .. } if own.is_some() => Lane::Own,
            Message::Foreign { .. } if own.is_some() => Lane::Kin,
            Message::Foreign { .. } => Lane::Foreign,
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
        // A renderer may not fill this process and the services with bodies.
        let bytes = body.len();
        let held: usize = self.waiting.values().map(|w| w.body).sum();
        if full
            || held + bytes > MAX_PENDING_BODY_BYTES
            || self.server(lane).requests == MAX_REQUESTS
        {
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
            (server.service.as_ref()).is_some_and(|s| s.commands.send((message, body)).is_ok());
        if !sent {
            self.fail(lane);
            return refusal(id);
        }
        let id = Some(id);
        let waiting = Waiting {
            id,
            lane,
            own,
            body: bytes,
        };
        self.waiting.insert(number, waiting);
        (Message::Queued, vec![])
    }
    /// Opens a WebSocket that the broker has checked. `own` is the URL of its handshake when
    /// that has cookies: to the origin of `root`, the page's, or another of its site. The answer
    /// is `Queued` or the end.
    pub(super) fn open(&mut self, root: &Url, id: u32, act: Socket, own: Option<Url>) -> Packet {
        let lane = match &own {
            Some(target) if target.origin() == root.origin() => Lane::Own,
            Some(_) => Lane::Kin,
            None => Lane::Foreign,
        };
        if !matches!(act, Socket::Open { .. })
            || self.lines.len() + self.lost.len() >= MAX_SOCKETS
            || self.lines.values().any(|l| l.id == id)
            || self.server(lane).requests == MAX_REQUESTS
            || (self.server(lane).service.is_none() && !self.start(lane))
        {
            return ended(id);
        }
        self.last += 1;
        self.server(lane).requests += 1;
        let line = Line {
            id,
            lane,
            own,
            unsent: VecDeque::new(),
            unread: 0,
            closing: false,
        };
        self.lines.insert(self.last, line);
        self.tell(lane, self.last, act, vec![]);
        (Message::Queued, vec![])
    }
    /// Passes on what the renderer says about an open WebSocket. One that has ended meanwhile
    /// needs nothing. `false` when the renderer breaks the rules.
    pub(super) fn say(&mut self, id: u32, act: Socket, body: Vec<u8>) -> bool {
        let unsent: usize = self.lines.values().flat_map(|l| &l.unsent).sum();
        let Some((&number, line)) = self.lines.iter_mut().find(|(_, l)| l.id == id) else {
            return !matches!(
                act,
                Socket::Open { .. }
                    | Socket::Opened { .. }
                    | Socket::Sent(_)
                    | Socket::Closed { .. }
            );
        };
        let lane = line.lane;
        let act = match act {
            Socket::Text | Socket::Binary => {
                if line.closing {
                    return true;
                }
                let cost = body.len() + MESSAGE_COST;
                if unsent + cost > MAX_UNSENT {
                    self.hang_up(number);
                    self.lost.push(id);
                    return true;
                }
                line.unsent.push_back(cost);
                act
            }
            Socket::Close { .. } => {
                if std::mem::replace(&mut line.closing, true) {
                    return true;
                }
                act
            }
            Socket::Read(cost) => {
                let cost = (cost as usize).min(line.unread);
                if cost < MESSAGE_COST {
                    return true;
                }
                line.unread -= cost;
                Socket::Read(cost as u32)
            }
            Socket::Drop => {
                self.hang_up(number);
                return true;
            }
            _ => return false,
        };
        self.tell(lane, number, act, body);
        true
    }
    /// Forgets a WebSocket and lets the service do the same.
    fn hang_up(&mut self, number: u32) -> Option<Line> {
        let line = self.lines.remove(&number)?;
        self.tell(line.lane, number, Socket::Drop, vec![]);
        Some(line)
    }
    fn tell(&mut self, lane: Lane, id: u32, act: Socket, body: Vec<u8>) {
        let message = (Message::Socket { id, act }, body);
        let sent =
            (self.server(lane).service.as_ref()).is_some_and(|s| s.commands.send(message).is_ok());
        if !sent {
            self.fail(lane);
        }
    }
    /// What a service says about a WebSocket, for the renderer: without the cookies, which go in
    /// the jar. `None` for one that the renderer has given up.
    fn heard(
        &mut self,
        number: u32,
        act: Socket,
        body: Vec<u8>,
        jar: Option<&CookieJar>,
    ) -> Option<Packet> {
        let line = self.lines.get_mut(&number)?;
        let id = line.id;
        let act = match act {
            Socket::Opened { protocol, cookies } => {
                if let (Some(jar), Some(target)) = (jar, &line.own) {
                    jar.store_response(target, &cookies);
                }
                Socket::Opened {
                    protocol,
                    cookies: vec![],
                }
            }
            Socket::Sent(_) => {
                line.unsent.pop_front()?;
                act
            }
            Socket::Text | Socket::Binary => {
                line.unread += body.len() + MESSAGE_COST;
                act
            }
            Socket::Closed { .. } => {
                self.hang_up(number);
                act
            }
            _ => {
                self.hang_up(number);
                return Some(ended(id));
            }
        };
        Some((Message::Socket { id, act }, body))
    }
    fn start(&mut self, lane: Lane) -> bool {
        let (executable, replies) = (self.executable.clone(), self.sender.clone());
        let wake = self.wake.clone();
        let server = self.server(lane);
        if server.starts == MAX_STARTS {
            return false;
        }
        server.starts += 1;
        if server.starts > 1 {
            // The one before it knew where the host was found. A name could be anywhere by now,
            // so it counts as public.
            server.args.extend(server.again.take());
        }
        let start = (lane, server.starts);
        server.service = Service::spawn(&executable, &server.args, replies, start, wake).ok();
        server.service.is_some()
    }

    /// One finished request or one event of a WebSocket, waiting for it up to `wait`. `jar` takes
    /// the cookies of a handshake.
    pub(super) fn poll(&mut self, wait: Duration, jar: Option<&CookieJar>) -> Option<News> {
        let end = Instant::now() + wait;
        loop {
            if let Some(id) = self.refused.pop() {
                return Some(News::Done(Done {
                    id: Some(id),
                    response: None,
                    body: vec![],
                    own: None,
                }));
            }
            if let Some(id) = self.lost.pop() {
                return Some(News::Socket(ended(id)));
            }
            if self.waiting.is_empty() && self.lines.is_empty() {
                return None;
            }
            let now = Instant::now();
            // A tab in the background asks for nothing. Its answers may be old but are ready.
            let stuck = [Lane::Own, Lane::Kin, Lane::Foreign]
                .into_iter()
                .find(|&lane| {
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
                    let (id, response, body) = match packet {
                        Some((Message::Fetched { id, response }, body)) => (id, response, body),
                        Some((
                            Message::Beginning {
                                id,
                                status,
                                headers,
                            },
                            body,
                        )) if (self.waiting.get(&id)).is_some_and(|w| {
                            w.lane == lane && w.own.as_ref().is_some_and(|o| o.document.is_some())
                        }) =>
                        {
                            let waiting = &self.waiting[&id];
                            return Some(News::Begun(Done {
                                id: waiting.id,
                                response: Some((status, headers)),
                                body,
                                own: waiting.own.clone(),
                            }));
                        }
                        Some((Message::Socket { id, act }, body))
                            if self.lines.get(&id).is_none_or(|l| l.lane == lane) =>
                        {
                            if let Some(packet) = self.heard(id, act, body, jar) {
                                return Some(News::Socket(packet));
                            }
                            continue;
                        }
                        _ => {
                            self.fail(lane);
                            continue;
                        }
                    };
                    match self.waiting.remove(&id) {
                        Some(w) if w.lane == lane => {
                            return Some(News::Done(Done {
                                id: w.id,
                                response,
                                body,
                                own: w.own,
                            }));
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
        let sent =
            (self.server(lane).service.as_ref()).is_some_and(|s| s.commands.send(message).is_ok());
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
        for number in self.lines.keys().copied().collect::<Vec<_>>() {
            self.hang_up(number);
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
            self.lost.clear();
            let end = Instant::now() + FAREWELL;
            while self.waiting.values().any(counts)
                && let Some(news) = self.poll(end.saturating_duration_since(Instant::now()), None)
            {
                if let News::Begun(mut done) | News::Done(mut done) = news {
                    done.keep_cookies(Some(&jar));
                }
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
        let gone = self.lines.extract_if(.., |_, l| l.lane == lane);
        self.lost.extend(gone.map(|(_, l)| l.id));
    }
}

#[test]
fn a_service_that_dies_refuses_its_own_requests_and_is_started_a_few_times_only() {
    let root = Url::parse("https://a.example/").unwrap();
    // The test harness ends at once: it does not know the arguments of a service.
    let program = std::env::current_exe().unwrap();
    let mut requests = Requests::new(
        program,
        &root,
        vec!["--no-such-argument".into()],
        Arc::new(|| {}),
    );
    let foreign = |id| Message::Foreign {
        id,
        url: "https://b.example/a.png".into(),
        kind: lode_ipc::Kind::Image,
        method: Method::Get,
        headers: vec![],
        content_type: None,
        credentials: false,
        cookie: None,
        sender: lode_ipc::Sender::Unnamed,
        referrer: None,
    };
    let own = |id| Message::Fetch {
        id,
        url: "https://a.example/a.png".into(),
        kind: lode_ipc::Kind::Image,
        method: Method::Get,
        headers: vec![],
        content_type: None,
        referrer: None,
        credentials: true,
        discreet: false,
        cookie: None,
        from: None,
        posted: None,
    };
    let note = || Own {
        target: root.clone(),
        method: Method::Get,
        credentials: true,
        entry: false,
        document: None,
        from: None,
        posted: false,
    };
    let answer = |requests: &mut Requests| match requests.poll(Duration::from_secs(10), None)? {
        News::Done(done) => Some(done),
        News::Begun(begun) => panic!("{:?}", begun.id),
        News::Socket(packet) => panic!("{packet:?}"),
    };
    for start in 1..=MAX_STARTS as u32 {
        assert_eq!(
            requests.ask(foreign(start), vec![], None).0,
            Message::Queued
        );
        let done = answer(&mut requests).unwrap();
        assert_eq!((done.id, done.response.is_none()), (Some(start), true));
    }
    assert_eq!(requests.ask(foreign(9), vec![], None), refusal(9));
    // The other service has its own starts. What was given up is not answered twice.
    assert_eq!(
        requests.ask(own(4), vec![], Some(note())).0,
        Message::Queued
    );
    requests.give_up();
    assert_eq!(answer(&mut requests).unwrap().id, Some(4));
    assert!(answer(&mut requests).is_none());
    // One with cookies for another origin has a service of its own too.
    let kin = requests.ask(foreign(5), vec![], Some(note()));
    assert_eq!(kin.0, Message::Queued);
    assert_eq!(answer(&mut requests).unwrap().id, Some(5));
    assert_eq!(requests.kin.starts, 1);
    // A request in the wrong lane goes nowhere.
    assert_eq!(requests.ask(own(5), vec![], None).0, Message::Refused);
}

#[test]
fn sockets_have_bounds_and_end_with_their_service() {
    let root = Url::parse("https://a.example/").unwrap();
    let program = std::env::current_exe().unwrap();
    let mut requests = Requests::new(
        program,
        &root,
        vec!["--no-such-argument".into()],
        Arc::new(|| {}),
    );
    let open = || Socket::Open {
        url: "wss://a.example/".into(),
        protocols: vec![],
        cookie: None,
    };
    let hear = |requests: &mut Requests, number, act, len: usize| {
        requests.heard(number, act, vec![0; len], None).map(|p| p.0)
    };
    let queued = (Message::Queued, vec![]);
    assert_eq!(requests.open(&root, 7, open(), Some(root.clone())), queued);
    // The harness that plays the service ends at once. Until the end has been read, no write may
    // find that out: the messages go to a queue that nobody writes to it.
    let (commands, _queue) = mpsc::channel();
    let server = requests.server(Lane::Own);
    server.service.as_mut().unwrap().commands = commands;
    // The same number twice, or something that is no opening.
    assert_eq!(
        requests.open(&root, 7, open(), Some(root.clone())),
        ended(7)
    );
    assert_eq!(requests.open(&root, 8, Socket::Drop, None), ended(8));

    // The renderer never sees a cookie, and learns nothing with a number that is not its own.
    let opened = |cookies: &[&str]| Socket::Opened {
        protocol: "p".into(),
        cookies: cookies.iter().map(|c| c.to_string()).collect(),
    };
    let act = opened(&[]);
    assert_eq!(
        hear(&mut requests, 1, opened(&["a=1"]), 0),
        Some(Message::Socket { id: 7, act })
    );
    assert_eq!(hear(&mut requests, 7, Socket::Text, 1), None);
    // `Sent` without a message is nothing.
    assert_eq!(hear(&mut requests, 1, Socket::Sent(1), 0), None);

    // Only what the renderer got can be read.
    assert!(hear(&mut requests, 1, Socket::Binary, 10).is_some());
    assert_eq!(requests.lines[&1].unread, 10 + MESSAGE_COST);
    assert!(requests.say(7, Socket::Read(1), vec![]));
    assert_eq!(requests.lines[&1].unread, 10 + MESSAGE_COST);
    assert!(requests.say(7, Socket::Read(u32::MAX), vec![]));
    assert_eq!(requests.lines[&1].unread, 0);

    // What only a service says is a broken renderer.
    assert!(!requests.say(7, Socket::failed(), vec![]));
    assert!(!requests.say(9, Socket::Sent(1), vec![]));
    assert!(requests.say(9, Socket::Text, vec![]));

    // Too much on its way out ends the connection.
    let half = MAX_UNSENT / 2;
    assert!(requests.say(7, Socket::Binary, vec![0; half]));
    assert!(requests.lost.is_empty());
    assert!(requests.say(7, Socket::Binary, vec![0; half]));
    let wait = Duration::from_secs(10);
    let mut end = |id| match requests.poll(wait, None) {
        Some(News::Socket(packet)) => assert_eq!(packet, ended(id)),
        _ => panic!("no end of {id}"),
    };
    end(7);

    // Now the end of the service is read, sooner or later.
    for id in 0..=MAX_SOCKETS as u32 {
        let own = Some(root.clone());
        let answer = requests.open(&root, id, open(), own);
        assert!(answer == queued || answer == ended(id));
    }
    assert!(requests.lines.len() + requests.lost.len() <= MAX_SOCKETS);
    let mut ends = 0;
    while let Some(News::Socket((Message::Socket { act, .. }, _))) = requests.poll(wait, None) {
        assert_eq!(act, Socket::failed());
        ends += 1;
    }
    assert!((1..=MAX_SOCKETS).contains(&ends));
    assert!(requests.lines.is_empty());
}
