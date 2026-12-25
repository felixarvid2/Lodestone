//! Process ownership, request routing and bounded crash recovery.
#[path = "children.rs"]
mod children;
#[path = "history.rs"]
mod history;
#[path = "process.rs"]
mod process;
#[path = "requests.rs"]
mod requests;
use super::network;
use lode_ipc::{Input, Leave, Message, Size, Socket};
use lode_net::{AddressSpace, CookieJar, SameSite, SiteContext};
use lodestone::{Frame, Url};
use process::Process;
use requests::{Done, News, Own, Requests, ended, refusal};
use std::io::{self, ErrorKind};
use std::time::{Duration, Instant};
#[derive(Clone)]
pub(super) struct Source {
    pub(super) url: Url,
    pub(super) local: Option<Vec<u8>>,
    /// A link on another site led here: `SameSite=Strict` cookies stay at home.
    pub(super) foreign: bool,
    /// Another origin's redirect or frame led here: the addresses the page may be loaded from.
    pub(super) within: Option<AddressSpace>,
    /// The page of another origin that led here, as the first request names it.
    pub(super) referrer: Option<String>,
    /// The form of a page of another origin that led here. Not again for a reload or on the way
    /// back.
    pub(super) post: Option<Post>,
}
/// What a form sends to a page of another origin.
#[derive(Clone)]
pub(super) struct Post {
    content_type: String,
    body: Vec<u8>,
    /// The `Origin` header: the form's page, or `null` when it is not named.
    sender: String,
}
impl Post {
    /// `None` for a body that no form sends.
    pub(super) fn new(content_type: String, body: Vec<u8>, from: Option<String>) -> Option<Self> {
        network::form_type(&content_type).then(|| Self {
            content_type,
            body,
            sender: from.unwrap_or_else(|| "null".into()),
        })
    }
}
impl Source {
    fn reach(&self) -> AddressSpace {
        network::reach(&self.url, self.within)
    }
    /// `target` as a redirect to another origin or the page itself leads there, without a click.
    fn leads(&self, target: Self, from: Option<String>, replaces: bool) -> Self {
        Self {
            foreign: self.local.is_some()
                || (replaces && self.foreign)
                || lode_net::Site::of(&self.url) != lode_net::Site::of(&target.url),
            within: Some(self.reach()),
            referrer: from,
            ..target
        }
    }
    pub(super) fn remote(url: Url, allow: bool) -> io::Result<Self> {
        if !allow {
            return Err(io::Error::other(
                "network access is off; pass --allow-network",
            ));
        }
        if !network::allowed(&url) {
            return Err(io::Error::other("URL denied by isolated network policy"));
        }
        Ok(Self {
            url,
            local: None,
            foreign: false,
            within: None,
            referrer: None,
            post: None,
        })
    }
}
#[derive(Clone)]
pub(super) struct Settings {
    pub(super) downloads: bool,
    pub(super) fonts: std::sync::Arc<[Vec<u8>]>,
    pub(super) remote: bool,
    pub(super) executable: std::path::PathBuf,
    pub(super) size: Size,
    pub(super) scripts: bool,
    pub(super) events: bool,
    pub(super) full: bool,
    pub(super) window: bool,
    pub(super) network: bool,
    /// Called when an answer or an event of a WebSocket has come, from another thread.
    pub(super) wake: requests::Wake,
    /// Shared by the tabs of a window. No child process gets it.
    pub(super) cookies: Option<CookieJar>,
}
type Packet = (Message, Vec<u8>);
/// Redirects between origins that a tab follows on its own, without a click or a new address.
const MAX_HOPS: usize = 20;
/// A page that was open for this long is not one of a chain of redirects.
const STAY: Duration = Duration::from_secs(10);
/// How long the renderer waits here for a request before its page goes on.
const POLL: Duration = Duration::from_millis(10);
/// How often a page of a site is asked at least, however little it has to do.
const REST: Duration = Duration::from_secs(1);
/// Time that a command keeps when requests have used up the rest.
const RESERVE: Duration = Duration::from_secs(10);
/// The same while the page itself is awaited: without it there is nothing to keep time for.
const PAGE_RESERVE: Duration = Duration::from_secs(2);
/// What a page that came late still gets for its scripts and styles, as far as time allows.
const LATE_PAGE: Duration = Duration::from_secs(5);
/// Only the trusted service supplies file bytes. A renderer can at most
/// nominate the most recent response to a top-level user navigation.
pub(super) struct Download {
    pub(super) origin: String,
    pub(super) name: String,
    pub(super) body: Vec<u8>,
}

struct Candidate {
    expires: Instant,
    response: Option<(String, Vec<u8>)>,
}

impl Candidate {
    fn offer(self, url: String, name: String, root: &Url) -> Option<Download> {
        let (actual, body) = self.response?;
        if Instant::now() >= self.expires
            || url != actual
            || network::authorize(root, &url, lode_ipc::Kind::Document).is_none()
        {
            return None;
        }
        Some(Download {
            origin: root.origin().ascii_serialization(),
            name,
            body,
        })
    }
}

#[test]
fn download_requires_a_live_exact_same_origin_response() {
    let root = Url::parse("https://a.example/").unwrap();
    let candidate = |url: &str| Candidate {
        expires: Instant::now() + Duration::from_secs(5),
        response: Some((url.to_owned(), vec![1])),
    };
    let allowed = "https://a.example/file";
    let foreign = "https://b.example/file";
    assert!(
        candidate(allowed)
            .offer(allowed.into(), "a".into(), &root)
            .is_some()
    );
    assert!(
        candidate(allowed)
            .offer(root.to_string(), "a".into(), &root)
            .is_none()
    );
    assert!(
        candidate(foreign)
            .offer(foreign.into(), "a".into(), &root)
            .is_none()
    );
    let mut stale = candidate(allowed);
    stale.expires = Instant::now();
    assert!(stale.offer(allowed.into(), "a".into(), &root).is_none());
}

#[test]
fn a_renderer_names_neither_cookies_nor_what_led_to_a_request() {
    let foreign = |cookie| Message::Foreign {
        id: 1,
        url: "https://api.a.test/".into(),
        kind: lode_ipc::Kind::Connect,
        method: lode_ipc::Method::Get,
        headers: vec![],
        content_type: None,
        credentials: true,
        cookie,
        sender: lode_ipc::Sender::Own,
        referrer: None,
    };
    let fetch = |cookie| Message::Fetch {
        id: 1,
        url: "https://a.test/".into(),
        kind: lode_ipc::Kind::Connect,
        method: lode_ipc::Method::Get,
        headers: vec![],
        content_type: None,
        referrer: None,
        credentials: true,
        discreet: false,
        cookie,
        from: None,
        posted: None,
    };
    for message in [&foreign as &dyn Fn(Option<String>) -> Message, &fetch] {
        assert!(!forged(&message(None)));
        assert!(forged(&message(Some("id=1".to_owned()))));
    }
}

#[test]
fn a_redirect_reaches_no_narrower_address_space_than_any_page_before_it() {
    let page = |url: &str, within| Source {
        within,
        ..Source::remote(Url::parse(url).unwrap(), true).unwrap()
    };
    use AddressSpace::{Loopback, Private, Public};
    assert_eq!(page("https://a.example/", None).reach(), Public);
    assert_eq!(page("http://192.168.1.1/", None).reach(), Private);
    assert_eq!(page("http://localhost/", None).reach(), Loopback);
    assert_eq!(page("http://localhost/", Some(Public)).reach(), Public);
    assert_eq!(page("http://localhost/", Some(Private)).reach(), Private);
    // The same for a script, a refresh and a form of a page.
    let led = |from: &str, to: &str| page(from, None).leads(page(to, None), None, false);
    let there = led("https://a.example/", "http://localhost/");
    assert_eq!((there.within, there.foreign), (Some(Public), true));
    let there = led("https://a.example/", "https://b.a.example/");
    assert_eq!((there.within, there.foreign), (Some(Public), false));
}

struct Site {
    document_status: Option<u16>,
    candidate: Option<Candidate>,
    renderer: Process,
    /// `None` for a local page, which has no network.
    requests: Option<Requests>,
    /// An answer that was read before the renderer asked for one.
    ready: Option<Packet>,
    /// The page's own request was redirected here, to another origin. The renderer is refused
    /// the answer; the session opens the address in a new one.
    redirect: Option<(Url, Option<String>)>,
    /// How many requests came, and how many of them for the document. Only the answer to the
    /// last of those counts.
    asked: usize,
    documents: usize,
    /// The page itself, not a frame of another origin.
    top: bool,
    /// A sandboxed frame without an origin: what it sends must not have that of its address.
    boxed: bool,
    /// `None` in a frame of another site: third-party cookies are blocked.
    cookies: Option<CookieJar>,
    /// The first document was reached from another site and has not answered yet.
    entered: bool,
    /// Who led to it from another origin or embeds it, until it has answered.
    from: Option<String>,
    /// What the next request for the document sends, and whether it still has to: only a 307 or
    /// 308 answer has it sent again.
    post: Option<Post>,
    posting: bool,
}
/// The script-visible cookies of a page of `root`'s origin, never the HttpOnly ones.
fn visible(jar: &CookieJar, root: &Url, url: &str) -> Vec<lode_ipc::Cookie> {
    let Some(url) = network::authorize(root, url, lode_ipc::Kind::Document) else {
        return vec![];
    };
    jar.document_cookies(&url)
        .into_iter()
        .take(100)
        .map(|c| lode_ipc::Cookie {
            name: c.name,
            value: c.value,
            domain: (!c.host_only).then_some(c.domain),
            path: c.path,
            secure: c.secure,
            expires: c.expires,
            same_site: match c.same_site {
                SameSite::Strict => 'S',
                SameSite::Lax => 'L',
                SameSite::None => 'N',
            },
        })
        .collect()
}
impl Drop for Site {
    fn drop(&mut self) {
        if let (Some(requests), Some(jar)) = (self.requests.take(), self.cookies.take()) {
            requests.finish(jar);
        }
    }
}
impl Site {
    /// `near`: this page, and all that it is a frame in, are of one site.
    fn start(source: &Source, settings: &Settings, top: bool, near: bool) -> io::Result<Self> {
        settings.size.bytes()?;
        let requests = if source.local.is_none() {
            if !settings.network || !network::allowed(&source.url) {
                return Err(io::Error::other("network denied"));
            }
            let origin = source.url.origin().ascii_serialization();
            let mut args = vec!["--network-service", "--allow-network", &origin];
            args.extend(match source.within {
                Some(AddressSpace::Public) => Some("--public"),
                Some(AddressSpace::Private) => Some("--private"),
                Some(AddressSpace::Loopback) | None => None,
            });
            let args = args.into_iter().map(str::to_owned).collect();
            Some(Requests::new(
                settings.executable.clone(),
                &source.url,
                args,
                settings.wake.clone(),
            ))
        } else {
            None
        };
        let mut renderer = Process::spawn(&settings.executable, &["--renderer-process"])?;
        if settings.events {
            eprintln!(
                "renderer sandbox: seccomp active, Landlock {}, threads limited by the {}",
                if renderer.landlock {
                    "active"
                } else {
                    "unavailable"
                },
                if renderer.threads { "kernel" } else { "broker" }
            );
        }
        if !settings.fonts.is_empty() {
            let sizes = settings.fonts.iter().map(|f| f.len() as u32).collect();
            let reply = renderer.exchange(
                (Message::FontSet(sizes), settings.fonts.concat()),
                Instant::now() + Duration::from_secs(5),
            )?;
            if !matches!(reply, (Message::FontsReceived, _)) {
                return Err(invalid());
            }
        }
        Ok(Self {
            renderer,
            requests,
            ready: None,
            candidate: None,
            asked: 0,
            documents: 0,
            top,
            boxed: false,
            cookies: settings.cookies.clone().filter(|_| near),
            entered: source.foreign,
            from: source.referrer.clone(),
            redirect: None,
            document_status: None,
            post: source.post.clone(),
            posting: source.post.is_some(),
        })
    }
    fn loading(&self) -> bool {
        self.requests.as_ref().is_some_and(Requests::loading)
    }
    /// Checks a request to the page's own origin and adds its cookies. `None` refuses it.
    fn own(&mut self, root: &Url, message: &mut Message) -> io::Result<Option<Own>> {
        self.asked += 1;
        if self.asked > requests::MAX_REQUESTS {
            return Err(io::Error::other("renderer request limit"));
        }
        // Its cookies are those of all answers that came before it.
        self.catch_up(root);
        let target = network::request(root, message);
        let Message::Fetch {
            kind,
            method,
            credentials,
            cookie,
            from,
            referrer,
            discreet,
            content_type,
            posted,
            ..
        } = message
        else {
            return Ok(None);
        };
        let credentials = *credentials;
        let document = *kind == lode_ipc::Kind::Document;
        if document {
            // A newer navigation takes the place of the one before it.
            self.documents += 1;
            self.document_status = None;
            self.redirect = None;
            if let Some(candidate) = &mut self.candidate {
                candidate.response = None;
            }
        }
        let Some(target) = target else {
            return Ok(None);
        };
        if self.boxed && *method != lode_ipc::Method::Get {
            return Ok(None);
        }
        let first = document || (!self.top && *kind == lode_ipc::Kind::Frame);
        let entry = self.entered && first;
        if first && *method == lode_ipc::Method::Get {
            from.clone_from(&self.from);
        }
        // The renderer asks for the page, and the form that led to it is sent.
        if first
            && *method == lode_ipc::Method::Get
            && std::mem::take(&mut self.posting)
            && let Some(post) = &self.post
        {
            *method = lode_ipc::Method::Post;
            *content_type = Some(post.content_type.clone());
            *posted = Some(post.sender.clone());
            *referrer = None;
        }
        let (method, posted) = (*method, posted.is_some());
        let named = (from.clone().or(referrer.clone())).filter(|_| !*discreet);
        // Everything here is of the page's own origin, except what led to it.
        let context = match (entry, method) {
            (false, _) => SiteContext::SameSite,
            _ if !document => SiteContext::CrossSite,
            (true, lode_ipc::Method::Get) => SiteContext::CrossSiteNavigation,
            (true, _) => SiteContext::CrossSiteUnsafeNavigation,
        };
        *cookie = (self.cookies.as_ref())
            .filter(|_| credentials)
            .and_then(|jar| jar.cookie_header(&target, context));
        Ok(Some(Own {
            target,
            method,
            credentials,
            entry,
            document: document.then_some(self.documents),
            posted,
            from: named,
        }))
    }
    /// Adds the cookies to a request for another origin of the page's site, which then goes to a
    /// service of its own. `None` for any other request, which has none.
    fn kin(&mut self, root: &Url, message: &mut Message) -> Option<Own> {
        let target = network::kin(root, message).filter(|_| self.cookies.is_some())?;
        self.catch_up(root);
        let Message::Foreign { method, cookie, .. } = message else {
            return None;
        };
        *cookie = (self.cookies.as_ref())?.cookie_header(&target, SiteContext::SameSite);
        Some(Own {
            target,
            method: *method,
            credentials: true,
            entry: false,
            document: None,
            posted: false,
            from: None,
        })
    }
    /// Opens a WebSocket. Those to the origins of the page's site have their cookies.
    fn open_socket(&mut self, root: &Url, id: u32, mut act: Socket) -> io::Result<Packet> {
        let Socket::Open { url, cookie, .. } = &mut act else {
            return Err(invalid());
        };
        // Only the broker chooses the cookies.
        if cookie.is_some() {
            return Err(invalid());
        }
        self.catch_up(root);
        let target = Url::parse(url)
            .ok()
            .and_then(|url| network::socket(root, &url))
            .filter(|_| !self.boxed);
        let (Some(target), Some(requests)) = (target, &mut self.requests) else {
            return Ok(ended(id));
        };
        // The server sees who asks: the service writes `Origin`.
        let near = target.origin() == root.origin()
            || (self.cookies.is_some() && network::related(root, &target));
        let own = near.then_some(target);
        *cookie = (self.cookies.as_ref().zip(own.as_ref()))
            .and_then(|(jar, target)| jar.cookie_header(target, SiteContext::SameSite));
        Ok(requests.open(root, id, act, own))
    }
    /// Reads what has finished, up to the first answer for the renderer. The rest is of requests
    /// that it no longer waits for, but their cookies count.
    fn catch_up(&mut self, root: &Url) {
        if self.ready.is_none() {
            let packet = self.poll(root, Duration::ZERO);
            self.ready = Some(packet).filter(|p| p.0 != Message::Queued);
        }
    }
    /// One finished request for the renderer, or `Queued`.
    fn poll(&mut self, root: &Url, wait: Duration) -> Packet {
        if let Some(packet) = self.ready.take() {
            return packet;
        }
        let end = Instant::now() + wait;
        while let Some(requests) = &mut self.requests
            && let Some(news) = requests.poll(
                end.saturating_duration_since(Instant::now()),
                self.cookies.as_ref(),
            )
        {
            match news {
                News::Socket(packet) => return packet,
                News::Begun(begun) => {
                    if let Some(packet) = self.begin(begun) {
                        return packet;
                    }
                }
                News::Done(done) => {
                    if let Some(packet) = self.finish(root, done) {
                        return packet;
                    }
                }
            }
        }
        (Message::Queued, vec![])
    }
    /// The beginning of the page, without its cookies, as [`Self::finish`] does it for the end.
    /// `None` when the renderer no longer waits for it.
    fn begin(&mut self, mut begun: Done) -> Option<Packet> {
        begun.keep_cookies(self.cookies.as_ref());
        let (status, headers) = begun.response?;
        (begun.own?.document == Some(self.documents)).then_some(())?;
        let id = begun.id?;
        let beginning = Message::Beginning {
            id,
            status,
            headers,
        };
        Some((beginning, begun.body))
    }
    /// Takes from an answer what the renderer must not see. `None` when it was refused before.
    fn finish(&mut self, root: &Url, mut done: Done) -> Option<Packet> {
        done.keep_cookies(self.cookies.as_ref());
        let Done {
            id,
            mut response,
            mut body,
            own,
        } = done;
        if let Some(own) = own
            && let Some((status, headers)) = &response
        {
            if own.entry && !(300..400).contains(status) {
                self.entered = false;
            }
            if !(300..400).contains(status) && (own.document.is_some() || !self.top) {
                self.from = None;
            }
            if own.posted {
                self.posting = matches!(status, 307 | 308);
                if !self.posting {
                    self.post = None;
                }
            }
            let last = id.is_some() && own.document == Some(self.documents);
            if last {
                self.document_status = Some(*status);
            }
            if self.top
                && own.document.is_some()
                && let Some(next) = network::leaves(root, &own.target, own.method, *status, headers)
            {
                // Its address can hold a secret for the other origin.
                let from =
                    (own.from.as_deref()).and_then(|from| network::pass_on(from, &next, headers));
                self.redirect = last.then_some((next, from)).or(self.redirect.take());
                (response, body) = (None, vec![]);
            } else if last
                && *status == 200
                && own.method == lode_ipc::Method::Get
                && let Some(candidate) = &mut self.candidate
                && Instant::now() < candidate.expires
            {
                candidate.response = Some((own.target.to_string(), body.clone()));
            }
        }
        Some((Message::Fetched { id: id?, response }, body))
    }
    fn request(&mut self, root: &Url, mut packet: Packet) -> io::Result<Packet> {
        let copying = matches!(packet.0, Message::Copy);
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut limit = deadline - RESERVE;
        self.catch_up(root);
        loop {
            let (mut msg, bytes) = self.renderer.exchange(packet, deadline)?;
            if forged(&msg) {
                return Err(invalid());
            }
            match msg {
                Message::Cookies { .. } | Message::SetCookie { .. } => {
                    if Instant::now() >= deadline {
                        return Err(ErrorKind::TimedOut.into());
                    }
                    let jar = self.cookies.as_ref();
                    if let (Some(jar), Message::SetCookie { url, value }) = (jar, &msg)
                        && let Some(url) = network::authorize(root, url, lode_ipc::Kind::Document)
                    {
                        jar.set_document_cookie(&url, value);
                    }
                    let list = match (jar, &msg) {
                        (Some(jar), Message::Cookies { url } | Message::SetCookie { url, .. }) => {
                            visible(jar, root, url)
                        }
                        _ => vec![],
                    };
                    packet = (Message::CookieList(list), vec![]);
                }
                Message::Fetch { .. }
                | Message::Foreign { .. }
                | Message::Poll { .. }
                | Message::Cancel { .. }
                | Message::Socket { .. }
                    if Instant::now() >= deadline =>
                {
                    return Err(ErrorKind::TimedOut.into());
                }
                Message::Foreign { id, .. } => {
                    let allowed = network::foreign(root, &msg).is_some();
                    let kin = if allowed {
                        self.kin(root, &mut msg)
                    } else {
                        None
                    };
                    packet = match &mut self.requests {
                        Some(requests) if allowed && limit > Instant::now() => {
                            requests.ask(msg, bytes, kin)
                        }
                        _ => refusal(id),
                    };
                }
                Message::Fetch { id, .. } => {
                    let own = self.own(root, &mut msg)?;
                    let page = own.as_ref().is_some_and(|o| o.document.is_some());
                    let bytes = match &self.post {
                        Some(post) if own.as_ref().is_some_and(|o| o.posted) => post.body.clone(),
                        _ => bytes,
                    };
                    let limit = if page { deadline - PAGE_RESERVE } else { limit };
                    packet = match (&mut self.requests, own) {
                        (Some(requests), Some(own)) if limit > Instant::now() => {
                            requests.ask(msg, bytes, Some(own))
                        }
                        _ => refusal(id),
                    };
                }
                Message::Poll { wait } => {
                    let loading = self.loading();
                    let last = deadline - PAGE_RESERVE;
                    let time = if loading { last } else { limit } > Instant::now();
                    packet = self.poll(root, if wait && time { POLL } else { Duration::ZERO });
                    if !time && packet.0 == Message::Queued {
                        if let Some(requests) = &mut self.requests {
                            requests.give_up();
                        }
                        packet = self.poll(root, Duration::ZERO);
                    }
                    if loading && !self.loading() {
                        limit = limit.max((Instant::now() + LATE_PAGE).min(last));
                    }
                }
                Message::Socket {
                    id,
                    act: act @ Socket::Open { .. },
                } => packet = self.open_socket(root, id, act)?,
                Message::Socket { id, act } => {
                    if !(self.requests.as_mut()).is_none_or(|r| r.say(id, act, bytes)) {
                        return Err(invalid());
                    }
                    packet = (Message::Queued, vec![]);
                }
                Message::Cancel { id } => {
                    if let Some(requests) = &mut self.requests {
                        requests.cancel(id);
                    }
                    packet = (Message::Queued, vec![]);
                }
                Message::Update { ref leave, .. }
                    if !bytes.is_empty()
                        && !copying
                        && leave.as_ref().is_none_or(|l| l.post.is_none()) =>
                {
                    return Err(invalid());
                }
                Message::Failure(error) => return Err(io::Error::other(clean(&error))),
                _ => return Ok((msg, bytes)),
            }
        }
    }
}
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}
/// Whether a renderer's message holds what only the broker says: the cookies of a request, and the
/// page or the form that led to it.
fn forged(msg: &Message) -> bool {
    match msg {
        Message::Fetch {
            cookie,
            from,
            posted,
            ..
        } => cookie.is_some() || from.is_some() || posted.is_some(),
        Message::Foreign { cookie, .. } => cookie.is_some(),
        _ => false,
    }
}
fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "unexpected renderer response")
}
// A renderer cannot spontaneously change hit testing. Only a
// host-requested reading trial can select one of the two presets.
fn expected_zoom(current: f32, reported: f32, reading: bool) -> bool {
    reported == current || (reading && current == 1. && matches!(reported, 1.1 | 1.5))
}

#[test]
fn only_an_explicit_reading_trial_may_select_a_preset() {
    for zoom in [0.25, 1.1, 1.5, 5.] {
        assert!(!expected_zoom(1., zoom, false));
        assert!(expected_zoom(zoom, zoom, false));
        assert!(!expected_zoom(zoom, 1., true));
    }
    assert!(expected_zoom(1., 1.1, true));
    assert!(expected_zoom(1., 1.5, true));
    assert!(!expected_zoom(1., 1.2, true));
    assert!(!expected_zoom(1.1, 1.5, true));
}

fn crashed(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::BrokenPipe
            | ErrorKind::TimedOut
            | ErrorKind::UnexpectedEof
            | ErrorKind::ConnectionReset
    )
}

pub(super) struct Session {
    pub(super) download: Option<Download>,
    children: children::Children,
    site: Option<Site>,
    source: Source,
    history: history::History,
    settings: Settings,
    recovered: bool,
    hops: usize,
    /// When the page was opened.
    opened: Instant,
    /// Where the page goes on its own with the next step, and whether that replaces its entry.
    leaving: Option<(Source, bool)>,
    pub(super) zoom: f32,
    pub(super) pending: bool,
    pub(super) find: Option<lode_ipc::FindCount>,
    pub(super) title: String,
    /// When the page has something to do. A moment, not a time to wait: a question to the page
    /// brings no new one, and must not put the page's timers off.
    pub(super) next: Option<Instant>,
    pub(super) quiet: bool,
}
impl Session {
    pub(super) fn new(source: Source, settings: Settings) -> io::Result<Self> {
        let mut s = Self::unstarted(source, settings);
        if let Err(e) = s.start() {
            s.recover(e)?;
        }
        Ok(s)
    }
    pub(super) fn unstarted(source: Source, settings: Settings) -> Self {
        Self {
            download: None,
            children: Default::default(),
            site: None,
            source,
            history: Default::default(),
            settings,
            recovered: false,
            hops: 0,
            opened: Instant::now(),
            leaving: None,
            zoom: 1.,
            title: String::new(),
            pending: false,
            find: None,
            next: None,
            quiet: false,
        }
    }
    pub(super) fn renderer_id(&self) -> Option<u32> {
        self.site.as_ref().map(|s| s.renderer.id())
    }
    pub(super) fn address(&self) -> &str {
        if self.source.local.is_some() {
            ""
        } else {
            self.source.url.as_str()
        }
    }

    /// Only the host's address window can issue this command.
    pub(super) fn navigate(&mut self, url: Url) -> io::Result<()> {
        let target = Source::remote(url, self.settings.network)?;
        self.history.visit(&mut self.source, target);
        self.recovered = false;
        self.start()
    }

    pub(super) fn traverse(&mut self, forward: bool) -> io::Result<()> {
        if self.history.in_view(forward) {
            return self.step(Message::Traverse { forward });
        }
        if self
            .history
            .traverse(&mut self.source, forward, self.settings.network)
        {
            self.recovered = false;
            self.start()?;
        }
        Ok(())
    }

    pub(super) fn stop(&mut self) {
        self.history.detach();
        self.children = Default::default();
        self.site = None;
        self.download = None;
        self.find = None;
        self.pending = false;
        self.next = None;
        self.leaving = None;
    }
    fn resize(&mut self, size: Size) -> io::Result<()> {
        size.bytes()?;
        if !(0.25..=8.).contains(&(size.scale.clamp(0.25, 8.) * self.zoom)) {
            return Err(io::Error::new(ErrorKind::InvalidInput, "invalid scale"));
        }
        self.settings.size = size;
        Ok(())
    }

    pub(super) fn restart(&mut self, size: Size, address: Option<Url>) -> io::Result<()> {
        self.resize(size)?;
        if let Some(url) = address {
            self.navigate(url)
        } else {
            self.start()
        }
    }
    pub(super) fn start(&mut self) -> io::Result<()> {
        self.hops = 0;
        self.open(None)
    }
    fn led(&self, url: Url, from: Option<String>, replaces: bool) -> io::Result<Source> {
        let target = Source::remote(url, self.settings.network)?;
        Ok(self.source.leads(target, from, replaces))
    }
    /// Continues there with a new renderer. It `replaces` the current entry unless a page was
    /// already open there.
    fn follow(
        &mut self,
        target: Source,
        replaces: bool,
        candidate: Option<Candidate>,
    ) -> io::Result<()> {
        self.hops += 1;
        if self.hops > MAX_HOPS {
            self.stop();
            return Err(io::Error::other("too many redirects"));
        }
        if replaces {
            self.source = target;
        } else {
            self.history.visit(&mut self.source, target);
            self.recovered = false;
        }
        self.open(candidate)?;
        if !replaces && let Some(download) = self.download.take() {
            // The link led to a file, not to a page to show. Back to where the click was.
            self.traverse(false)?;
            self.download = Some(download);
        }
        Ok(())
    }
    /// `candidate`: the click that led here can still end in a download.
    fn open(&mut self, candidate: Option<Candidate>) -> io::Result<()> {
        self.stop();
        self.opened = Instant::now();
        self.children.within = self.source.within;
        let mut site = Site::start(&self.source, &self.settings, true, true)?;
        site.candidate = candidate;
        // Not again for a reload or on the way back.
        let referrer = self.source.referrer.take();
        self.source.post = None;
        let Settings {
            size,
            scripts,
            full,
            events,
            window,
            ..
        } = self.settings;
        let msg = Message::Open {
            zoom: self.zoom,
            remote: self.settings.remote && self.source.local.is_none(),
            container: None,
            ancestors: vec![],
            url: self.source.url.to_string(),
            referrer,
            size,
            scripts,
            full,
            events,
            window,
            local: self.source.local.is_some(),
        };
        let reply = site.request(
            &self.source.url,
            (msg, self.source.local.clone().unwrap_or_default()),
        );
        if let Some((url, from)) = site.redirect.take() {
            let candidate = site.candidate.take();
            drop(site);
            return self.follow(self.led(url, from, true)?, true, candidate);
        }
        let (reply, body) = reply?;
        self.site = Some(site);
        if events && let Some(id) = self.renderer_id() {
            eprintln!("renderer pid: {id}");
        }
        self.update((reply, body), false, false)
    }
    fn recover(&mut self, e: io::Error) -> io::Result<()> {
        self.stop();
        // Interactive failures always go to the host error page. Only
        // unattended captures can retry once without a user decision.
        if self.settings.window || self.recovered || !crashed(&e) {
            return Err(e);
        }
        self.recovered = true;
        eprintln!("renderer exited or timed out, restarting once in a new sandbox");
        self.open(None)
    }
    fn request(&mut self, cmd: Message) -> io::Result<Packet> {
        self.site
            .as_mut()
            .ok_or_else(invalid)?
            .request(&self.source.url, (cmd, vec![]))
    }
    fn update(&mut self, (reply, body): Packet, user_click: bool, reading: bool) -> io::Result<()> {
        let Message::Update {
            quiet,
            history,
            zoom,
            find,
            title,
            events,
            next_ms,
            pending,
            download,
            leave,
            url,
        } = reply
        else {
            return Err(invalid());
        };
        if !expected_zoom(self.zoom, zoom, reading) {
            return Err(invalid());
        }
        let current = Url::parse(&url).map_err(|_| invalid())?;
        // This is a presentation hint only. The broker always validates the
        // reply, runs its timers and applies all changes to session state.
        self.quiet = quiet
            && leave.is_none()
            && self.source.url == current
            && self.title == title
            && self.find == find
            && self.zoom == zoom;
        if self.source.local.is_some() {
            if self.source.url != current {
                return Err(invalid());
            }
        } else if !network::allowed(&current) || current.origin() != self.source.url.origin() {
            return Err(invalid());
        }
        if let Some(site) = self.site.as_mut() {
            if current != self.source.url
                || site
                    .candidate
                    .as_ref()
                    .is_some_and(|c| Instant::now() >= c.expires)
            {
                site.candidate = None;
                self.download = None;
            }
            if let Some((url, name)) = download
                && let Some(candidate) = site.candidate.take()
            {
                self.download = candidate.offer(url, name, &current);
            }
        }
        self.zoom = zoom;
        if self.source.url != current {
            self.source.url = current;
            self.source.foreign = false;
        }
        self.history.observe(history, &self.source);
        let mut leaving = None;
        if let Some(leave) = leave
            && let Ok(url) = Url::parse(&leave.url)
            && network::can_navigate(&self.source.url, &url)
            && (url.origin() != self.source.url.origin() || self.source.local.is_some())
            && (leave.post.as_deref()).is_none_or(network::form_type)
        {
            let Leave {
                named,
                link,
                replaces,
                post,
                ..
            } = leave;
            let replaces = replaces || (pending && !user_click);
            let from = named
                .then(|| network::introduce(&self.source.url, &url))
                .flatten();
            if let Ok(mut target) = self.led(url, from.clone(), replaces) {
                target.post = post.and_then(|kind| Post::new(kind, body, from));
                if user_click && link {
                    // The user may go wherever a link leads.
                    target.within = None;
                    self.history.visit(&mut self.source, target);
                    self.recovered = false;
                    return self.start();
                }
                leaving = Some((target, replaces));
            }
        }
        if self.settings.remote && self.source.local.is_none() {
            let scale = self.scale();
            self.children.sync(
                self.site.as_mut().ok_or_else(invalid)?,
                &self.source.url,
                &self.settings,
                scale,
            )?;
            self.quiet &= !self.children.changed;
            // The page's own way elsewhere comes first.
            let tab = self.children.tab.take().map(|target| (target, false));
            leaving = leaving.or(tab);
        }
        let title = clean(&title);
        if self.title != title && !title.is_empty() {
            eprintln!("title: {title}");
        }
        self.title = title;
        self.pending = pending;
        self.find = find;
        for line in events.lines() {
            eprintln!("{}", clean(line));
        }
        let mut next = next_ms.map(|n| Duration::from_millis(n.clamp(1, 60000).into()));
        if leaving.is_some() {
            self.leaving = leaving;
            self.pending = true;
            next = Some(Duration::from_millis(1));
        }
        if self.source.local.is_none() {
            let all = next.into_iter().chain(self.children.next);
            next = Some(all.fold(REST, Duration::min));
        }
        self.next = next.map(|wait| Instant::now() + wait);
        Ok(())
    }
    /// How long the page can be left alone from now.
    pub(super) fn rest(&self) -> Duration {
        (self.next).map_or(REST, |at| at.saturating_duration_since(Instant::now()))
    }
    pub(super) fn scale(&self) -> f32 {
        self.settings.size.scale.clamp(0.25, 8.) * self.zoom
    }
    pub(super) fn accepts_zoom(&self, zoom: f32) -> bool {
        !self.settings.full
            && (0.25..=5.).contains(&zoom)
            && (0.25..=8.).contains(&(self.settings.size.scale.clamp(0.25, 8.) * zoom))
    }
    /// Only the window broker can initiate an OS clipboard gesture. Never
    /// infer one from a diagnostic, synthetic key or unsolicited Update.
    pub(super) fn clipboard(&mut self, paste: Option<String>) -> io::Result<Option<String>> {
        if !self.settings.window {
            return Ok(None);
        }
        let packet = match paste {
            Some(s) if s.len() > lode_ipc::MAX_CLIPBOARD || s.contains('\0') => return Ok(None),
            Some(s) => (Message::Paste, s.into_bytes()),
            None => (Message::Copy, vec![]),
        };
        let bytes = if self.children.parent_focused() {
            let copying = packet.0 == Message::Copy;
            let response = self
                .site
                .as_mut()
                .ok_or_else(invalid)?
                .request(&self.source.url, packet);
            match response.and_then(|(msg, bytes)| {
                let (text, body) = if copying {
                    (bytes, vec![])
                } else {
                    (vec![], bytes)
                };
                self.update((msg, body), false, false)?;
                Ok(text)
            }) {
                Ok(data) => data,
                Err(e) => {
                    self.recover(e)?;
                    return Ok(None);
                }
            }
        } else {
            let data = self.children.clipboard(packet);
            self.step(Message::Tick)?;
            data
        };
        Ok(String::from_utf8(bytes).ok().filter(|s| !s.is_empty()))
    }

    /// What a person sees on the page. Only the agent host asks.
    pub(super) fn read(&mut self, whole: bool) -> io::Result<lode_ipc::Content> {
        match self.request(Message::Read { whole })? {
            (Message::Content, bytes) => lode_ipc::Content::parse(&bytes),
            _ => Err(invalid()),
        }
    }
    /// Scrolls to a control of the last [`Session::read`]: where to click it.
    pub(super) fn reveal(&mut self, index: u16) -> io::Result<Option<(f32, f32)>> {
        let Message::Point(point) = self.request(Message::Reveal(index))?.0 else {
            return Err(invalid());
        };
        self.step(Message::Tick)?;
        Ok(point)
    }

    pub(super) fn step(&mut self, cmd: Message) -> io::Result<()> {
        let reading = matches!(cmd, Message::FitReading);
        // Embedded Views receive a single combined scale, bounded by
        // ViewConfig. Decline a step that they cannot reproduce exactly.
        if reading && (self.zoom != 1. || !self.accepts_zoom(1.5)) {
            return Ok(());
        }
        if let Message::Zoom(zoom) = cmd {
            if !self.accepts_zoom(zoom) {
                return Err(io::Error::new(ErrorKind::InvalidInput, "invalid zoom"));
            }
            self.zoom = zoom;
        }
        if let Message::Resize(size) = cmd {
            self.resize(size)?;
        }
        if let Some((target, replaces)) = self.leaving.take() {
            if self.opened.elapsed() > STAY {
                self.hops = 0;
            }
            let candidate = self.site.as_mut().and_then(|s| s.candidate.take());
            let candidate = candidate.filter(|c| Instant::now() < c.expires);
            // A file that comes instead of a page needs the page to come back to.
            let replaces = replaces && candidate.is_none();
            let result = self.follow(target, replaces, candidate);
            return result.or_else(|e| self.recover(e));
        }
        let cmd = if let Message::Input(ref event) = cmd
            && self.settings.remote
            && self.source.local.is_none()
        {
            match self.children.route(
                self.site.as_mut().ok_or_else(invalid)?,
                &self.source.url,
                event,
            ) {
                Ok(true) => Message::Tick,
                Ok(false) => cmd,
                Err(e) => return self.recover(e),
            }
        } else {
            cmd
        };
        let user_click = matches!(
            &cmd,
            Message::Input(Input::Button {
                down: false,
                button: 0,
                ..
            })
        ) || matches!(&cmd,Message::Input(Input::Key{key,pressed:true,..}) if key=="Enter");
        if user_click
            && self.settings.window
            && self.settings.downloads
            && self.settings.network
            && self.source.local.is_none()
            && let Some(site) = self.site.as_mut()
        {
            site.candidate = Some(Candidate {
                expires: Instant::now() + Duration::from_secs(5),
                response: None,
            });
        }
        // Never replay an input after a crash. Only reopen the committed GET
        // or the immutable local page supplied by the caller.
        if user_click {
            self.hops = 0;
        }
        let reply = self.request(cmd);
        let redirect =
            (self.site.as_mut()).and_then(|s| Some((s.redirect.take()?, s.candidate.take())));
        let result = match redirect {
            Some(((url, from), candidate)) => self
                .led(url, from, false)
                .and_then(|target| self.follow(target, false, candidate)),
            None => reply.and_then(|packet| self.update(packet, user_click, reading)),
        };
        if let Err(e) = result {
            self.recover(e)?;
        }
        Ok(())
    }
    /// The main site's HTTP result, independent of page-supplied log text.
    pub(super) fn document_status(&self) -> Option<u16> {
        self.site.as_ref()?.document_status
    }

    /// A sample spanning a renderer restart is unusable, even if a retry
    /// returned a complete screenshot. Never interpret page logs as timings.
    pub(super) fn contentful_paint(&mut self) -> io::Result<bool> {
        if self.recovered {
            return Err(io::Error::other(
                "renderer restarted during paint measurement",
            ));
        }
        let (Message::ContentfulPaint(painted), _) = self.request(Message::QueryPaint)? else {
            return Err(invalid());
        };
        Ok(painted)
    }

    pub(super) fn frame(&mut self) -> io::Result<Frame> {
        let packet = match self.request(Message::Render) {
            Ok(p) => p,
            Err(e) => {
                self.recover(e)?;
                self.request(Message::Render)?
            }
        };
        let (Message::Frame(size), rgba) = packet else {
            return Err(invalid());
        };
        let want = self.settings.size;
        if size.width != want.width
            || size.scale != want.scale
            || size.height < want.height
            || (!self.settings.full && size.height != want.height)
            || rgba.len() != size.bytes()?
        {
            return Err(invalid());
        }
        let mut frame = Frame {
            width: size.width,
            height: size.height,
            rgba,
        };
        self.children.compose(
            self.site.as_mut().ok_or_else(invalid)?,
            &self.source.url,
            size,
            &mut frame,
        )?;
        Ok(frame)
    }
}
