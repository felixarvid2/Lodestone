//! Broker-owned remote surfaces. A child pipe never reaches a sibling or
//! the parent renderer. The latter gets neither pixels nor response bytes.
use super::{Post, Settings, Site, Source, invalid, network};
use lode_ipc::{Input, Leave, Message, Size, Surface};
use lode_net::AddressSpace;
use lodestone::{Frame, Url};
use std::io;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

/// Frames in processes of their own at a time, in the whole page.
const MAX_FRAMES: usize = 8;
/// Of these, frames without a place in their document that one document may start.
const MAX_HIDDEN: usize = 4;
const MAX_STARTS: usize = 48;
/// The path of the inert page that holds a frame in the frame's renderer.
const WRAPPER: &str = ".lodestone-frame";

#[derive(Default)]
pub(super) struct Children {
    list: Vec<Child>,
    focused: Focus,
    press: Option<Focus>,
    hover: Option<u64>,
    canvas: Option<Size>,
    // One strong reference per admitted slot and one in the root.
    // Attempts are charged to the entire tree even after a process exits.
    starts: Arc<AtomicUsize>,
    ancestors: Vec<String>,
    /// The addresses the frames may be loaded from, besides what the owner's own URL says.
    pub(super) within: Option<AddressSpace>,
    /// Where a frame sends the tab.
    pub(super) tab: Option<Source>,
    /// The last [`Children::sync`] found that what the frames show has changed.
    pub(super) changed: bool,
    /// When a frame, or its owner because of one, has something to do.
    pub(super) next: Option<Duration>,
}
/// A frame of another process is shown at most this often, unless its owner is.
const PACE: Duration = Duration::from_millis(50);
// Do not redirect typing to another origin when a focused surface
// disappears, fails, or becomes fully covered. Require a fresh click or Tab.
#[derive(Clone, Copy, Default, PartialEq)]
enum Focus {
    #[default]
    Parent,
    Child(u64),
    Lost,
}
struct Child {
    surface: Surface,
    /// A URL of the origin it is at now: that of the surface until it leaves.
    target: Url,
    /// Where it goes in another origin, with the body of a form.
    leaving: Option<Leaving>,
    /// The user has clicked or typed in it since it came to its origin.
    activated: bool,
    site: Option<Site>,
    exposed: Vec<bool>,
    stride: usize,
    rows: usize,
    children: Children,
    /// Its owner knows that it has loaded.
    loaded: bool,
    /// Mail for it that its owner gave with the answer to its own.
    inbox: Vec<u8>,
    /// It had a renderer at the last [`Children::sync`].
    alive: bool,
}
type Leaving = (Leave, Vec<u8>);

fn letters(
    site: &mut Site,
    url: &Url,
    id: u64,
    loaded: bool,
    mail: Vec<u8>,
) -> io::Result<(bool, Vec<u8>)> {
    let (Message::Letters { loaded }, mail) =
        site.request(url, (Message::Exchange { id, loaded }, mail))?
    else {
        return Err(invalid());
    };
    Ok((loaded, mail))
}

impl Child {
    fn open(
        owner: &Url,
        settings: &Settings,
        surface: &Surface,
        source: &Source,
        ancestors: &[String],
    ) -> io::Result<(Site, Option<Leaving>)> {
        let target = &source.url;
        let boxed = (surface.sandbox.as_ref()).is_some_and(|s| {
            !s.split_ascii_whitespace()
                .any(|t| t.eq_ignore_ascii_case("allow-same-origin"))
        });
        // Third-party cookies are blocked.
        let near = !boxed
            && network::same_site(owner, target)
            && (ancestors.iter())
                .all(|a| Url::parse(a).is_ok_and(|a| network::same_site(&a, target)));
        let mut site = Site::start(source, settings, false, near)?;
        site.boxed = boxed;
        // Give the child only the embedding origin. The original path,
        // query, DOM and any parent capabilities stay in the top renderer.
        // The frame can come to be at a page of that origin, so this names none.
        let msg = Message::Open {
            zoom: 1., // Already included in the child surface scale.
            url: format!("{}/{WRAPPER}", owner.origin().ascii_serialization()),
            referrer: source.referrer.clone(),
            size: surface.size,
            local: false,
            remote: false,
            container: Some(Surface {
                url: target.to_string(),
                post: None,
                ..surface.clone()
            }),
            ancestors: ancestors.to_vec(),
            scripts: settings.scripts,
            full: false,
            events: false,
            window: settings.window,
        };
        let (Message::Update { leave, .. }, body) = site.request(target, (msg, vec![]))? else {
            return Err(invalid());
        };
        if settings.events {
            eprintln!("iframe {} renderer pid: {}", surface.id, site.renderer.id());
        }
        Ok((site, leave.map(|leave| (leave, body))))
    }
    /// Where it sends the tab, if it may: into the page's own origin from there, else only after the
    /// user has clicked or typed in it, and from a sandbox only with the flag for it.
    fn sends(&self, (leave, body): Leaving, settings: &Settings) -> Option<Source> {
        let url = Url::parse(&leave.url).ok()?;
        let top = self.children.ancestors.first()?;
        let own = self.target.origin().ascii_serialization();
        let flag = |name: &str| {
            let flags = self.surface.sandbox.as_deref().unwrap_or_default();
            (flags.split_ascii_whitespace()).any(|f| f.eq_ignore_ascii_case(name))
        };
        let may = if self.surface.sandbox.is_some() {
            flag("allow-top-navigation")
                || (self.activated && flag("allow-top-navigation-by-user-activation"))
        } else {
            self.activated || own == *top
        };
        if !may || !network::can_navigate(&self.target, &url) {
            return None;
        }
        let mut source = Source::remote(url, settings.network).ok()?;
        source.foreign = !network::same_site(&self.target, &source.url);
        source.within = Some(network::reach(&self.target, self.children.within));
        let boxed = self.site.as_ref().is_some_and(|s| s.boxed);
        source.foreign |= boxed;
        let named = leave.named && !(boxed && leave.post.is_some());
        source.referrer = named
            .then(|| network::introduce(&self.target, &source.url))
            .flatten();
        if let Some(kind) = leave.post {
            // The page's own origin is no other one to name, but the form is from there.
            let home = !boxed && self.target.origin() == source.url.origin();
            let from = (source.referrer.clone()).or_else(|| home.then(|| format!("{own}/")));
            source.post = Some(Post::new(kind, body, from)?);
        }
        Some(source)
    }
    /// Goes on to another origin, where its document asked to go: a new renderer and new services
    /// take the place of the old ones, with nothing of them. Its owner learns the origin, and can refuse it.
    fn leave(
        &mut self,
        (leave, body): Leaving,
        owner: &Url,
        parent: &mut Site,
        settings: &Settings,
    ) -> io::Result<()> {
        let url = Url::parse(&leave.url).map_err(|_| invalid())?;
        if url.origin() == self.target.origin()
            || !network::can_navigate(&self.target, &url)
            || !network::can_enter(owner, &url)
            || self.children.starts.fetch_add(1, Ordering::Relaxed) >= MAX_STARTS
        {
            return Err(invalid());
        }
        let mut source = Source::remote(url, settings.network)?;
        // One that another site led here, and whose answers so far were redirects, is still that.
        source.foreign = !network::same_site(&self.target, &source.url)
            || self.site.as_ref().is_some_and(|s| s.entered);
        source.within = Some(network::reach(&self.target, self.children.within));
        // It is a page of the frame that leads on, or a redirect before the first, and then who
        // led to that one.
        let led = (self.site.as_ref()).and_then(|s| Url::parse(s.from.as_deref()?).ok());
        // The `Origin` of a sandboxed frame is `null`, and then the form names no other.
        let boxed = self.site.as_ref().is_some_and(|s| s.boxed);
        let from = (leave.named && !(boxed && leave.post.is_some()))
            .then(|| network::introduce(led.as_ref().unwrap_or(&self.target), &source.url))
            .flatten();
        source.referrer = from.clone();
        if let Some(kind) = leave.post {
            source.post = Some(Post::new(kind, body, from).ok_or_else(invalid)?);
        }
        // A redirect that wants the form sent on: as for a page, a body never goes along.
        if source.post.is_none() && self.site.as_ref().is_some_and(|s| s.posting) {
            return Err(invalid());
        }
        // The old processes end first.
        self.site = None;
        let (id, origin) = (self.surface.id, source.url.origin().ascii_serialization());
        let moved = parent.request(owner, (Message::Move { id, origin }, vec![]))?;
        if !matches!(moved, (Message::Moved(true), _)) {
            return Err(invalid());
        }
        self.inbox.clear();
        self.exposed.clear();
        self.children = Children {
            within: source.within,
            starts: Arc::clone(&self.children.starts),
            ancestors: std::mem::take(&mut self.children.ancestors),
            ..Default::default()
        };
        (self.loaded, self.activated) = (false, false);
        let above = self.children.ancestors.len().saturating_sub(1);
        let above = &self.children.ancestors[..above];
        let (site, leaving) = Self::open(owner, settings, &self.surface, &source, above)?;
        (self.site, self.leaving) = (Some(site), leaving);
        self.target = source.url;
        Ok(())
    }
    /// Whether what it shows stays the same, and when it has something to do.
    fn command(&mut self, cmd: Message) -> io::Result<(bool, Option<Duration>)> {
        let site = self.site.as_mut().ok_or_else(invalid)?;
        let (
            Message::Update {
                quiet,
                next_ms,
                leave,
                ..
            },
            body,
        ) = site.request(&self.target, (cmd, vec![]))?
        else {
            return Err(invalid());
        };
        if let Some(leave) = leave {
            self.leaving = Some((leave, body));
        }
        Ok((quiet, next_ms.map(|n| Duration::from_millis(n.into()))))
    }
    /// Its process ended or said something it may not. Its owner goes on without it.
    fn stop(&mut self, why: &io::Error) {
        eprintln!("Frame stopped: {why}");
        self.disable();
    }
    fn disable(&mut self) {
        self.children = Children::default();
        self.site = None;
        self.exposed.clear();
    }
    fn pump(
        &mut self,
        owner: &Url,
        parent: &mut Site,
        settings: &Settings,
    ) -> io::Result<(bool, Option<Duration>)> {
        if let Some(leaving) = self.leaving.take() {
            // What it wrote to its owner before it left.
            self.answer(owner, parent)?;
            if leaving.0.top {
                self.children.tab = self.sends(leaving, settings);
            } else {
                self.leave(leaving, owner, parent, settings)?;
            }
            return Ok((false, Some(Duration::ZERO)));
        }
        let id = self.surface.id;
        if self.inbox.is_empty() {
            (_, self.inbox) = letters(parent, owner, id, false, vec![])?;
        }
        let before = self.answer(owner, parent)?;
        let (quiet, next) = self.command(Message::Tick)?;
        // What it wrote in that turn, its owner reads in its next one.
        let late = !self.inbox.is_empty();
        let wrote = self.answer(owner, parent)? || before;
        let next = next.map(|n| n.max(PACE));
        let more = wrote || late || !self.inbox.is_empty() || self.leaving.is_some();
        Ok((quiet, if more { Some(Duration::ZERO) } else { next }))
    }
    /// Gives it its mail and its owner what it wrote before. Whether there was something.
    fn answer(&mut self, owner: &Url, parent: &mut Site) -> io::Result<bool> {
        let site = self.site.as_mut().ok_or_else(invalid)?;
        let (loaded, reply) = {
            let mail = std::mem::take(&mut self.inbox);
            letters(site, &self.target, 0, false, mail)?
        };
        // Each document in it that has loaded is news once.
        let first = loaded && !std::mem::replace(&mut self.loaded, loaded);
        let news = first || !reply.is_empty();
        if news {
            (_, self.inbox) = letters(parent, owner, self.surface.id, first, reply)?;
        }
        Ok(news)
    }
    fn hit(&self, x: f32, y: f32) -> bool {
        let scale = f64::from(self.surface.size.scale);
        let (x, y) = (
            (f64::from(x) * scale).floor(),
            (f64::from(y) * scale).floor(),
        );
        self.surface.pointer
            && !self.surface.inert
            && x >= 0.
            && y >= 0.
            && x < self.stride as f64
            && y < self.rows as f64
            && self.exposed.get(y as usize * self.stride + x as usize) == Some(&true)
    }

    // Revealing a tab stop may scroll the owner. Never use a mask from
    // before that scroll or admit a replacement document during traversal.
    fn revealed(&mut self, parent: &mut Site, owner: &Url, canvas: Size) -> io::Result<bool> {
        let (Message::Surfaces(list), _) = parent.request(owner, (Message::Survey, vec![]))? else {
            return Err(invalid());
        };
        let Some(s) = list.into_iter().find(|s| s.id == self.surface.id) else {
            return Ok(false);
        };
        if s.url != self.surface.url
            || s.sandbox != self.surface.sandbox
            || s.size != self.surface.size
            || s.inert
        {
            return Ok(false);
        }
        let (Message::Frame(size), rgba) = parent.request(owner, (Message::Render, vec![]))? else {
            return Err(invalid());
        };
        if size != canvas {
            return Ok(false);
        }
        self.surface = s;
        let mut frame = Frame {
            width: size.width,
            height: size.height,
            rgba,
        };
        if let Err(e) = self.draw(parent, owner, size, &mut frame) {
            self.stop(&e);
            return Ok(false);
        }
        Ok(self.exposed.contains(&true))
    }

    fn draw(
        &mut self,
        parent: &mut Site,
        owner: &Url,
        size: Size,
        frame: &mut Frame,
    ) -> io::Result<()> {
        let s = &self.surface;
        let child = self.site.as_mut().ok_or_else(invalid)?;
        let (Message::Frame(viewport), rgba) =
            child.request(&self.target, (Message::Render, vec![]))?
        else {
            return Err(invalid());
        };
        if viewport != s.size {
            return Err(invalid());
        }
        let mut inner = Frame {
            width: viewport.width,
            height: viewport.height,
            rgba,
        };
        self.children
            .compose(child, &self.target, viewport, &mut inner)?;
        let (Message::Frame(canvas), mask) =
            parent.request(owner, (Message::Mask(s.id), vec![]))?
        else {
            return Err(invalid());
        };
        if canvas != size {
            return Err(invalid());
        }
        // Destination coverage, not source coverage: a magnified source
        // pixel may be visible on one side of an overlay and hidden on the other.
        self.stride = frame.width as usize;
        self.rows = frame.height as usize;
        self.exposed.clear();
        self.exposed.resize(self.stride * self.rows, false);
        let [a, b, c, d] = s.linear.map(f64::from);
        let (w, h) = (f64::from(inner.width), f64::from(inner.height));
        let bounds = |origin: i32, u: f64, v: f64, end: u32| {
            let lo = f64::from(origin) + u.min(0.) + v.min(0.);
            let hi = f64::from(origin) + u.max(0.) + v.max(0.);
            (lo.floor() as u32).min(end)..(hi.ceil() as u32).min(end)
        };
        let xs = bounds(s.x, a * w, c * h, frame.width);
        for y in bounds(s.y, b * w, d * h, frame.height) {
            for x in xs.clone() {
                let i = y as usize * self.stride + x as usize;
                let j = 4 * i;
                if frame.rgba[j..j + 4] != [255; 4] || mask[j..j + 4] != [0, 0, 0, 255] {
                    continue;
                }
                let (u, v) = s.local(f64::from(x) + 0.5, f64::from(y) + 0.5);
                if !(0.0..w).contains(&u) || !(0.0..h).contains(&v) {
                    continue;
                }
                let k = 4 * (v as usize * inner.width as usize + u as usize);
                frame.rgba[j..j + 4].copy_from_slice(&inner.rgba[k..k + 4]);
                self.exposed[i] = true;
            }
        }
        Ok(())
    }
}

impl Children {
    pub(super) fn sync(
        &mut self,
        parent: &mut Site,
        owner: &Url,
        settings: &Settings,
        scale: f32,
    ) -> io::Result<()> {
        let (Message::Surfaces(list), _) = parent.request(owner, (Message::Survey, vec![]))? else {
            return Err(invalid());
        };
        let shown = self.list.len();
        (self.changed, self.next) = (false, None);
        // Retire removed renderers before starting any replacement.
        self.list
            .retain(|c| list.iter().any(|s| s.id == c.surface.id));
        let mut next = Vec::<Child>::new();
        for s in list {
            if s.size.scale != scale || next.iter().any(|c| c.surface.id == s.id) {
                return Err(invalid());
            }
            let target = Url::parse(&s.url).map_err(|_| invalid())?;
            if !network::can_frame(owner, &target) {
                continue;
            }
            let mut child = if let Some(i) = self.list.iter().position(|c| c.surface.id == s.id) {
                let mut c = self.list.swap_remove(i);
                if c.surface.url != s.url || c.surface.sandbox != s.sandbox {
                    return Err(invalid());
                }
                if c.surface != s {
                    self.changed = true;
                    c.exposed.clear();
                    if c.surface.size != s.size
                        && let Err(e) = c.command(Message::Resize(s.size))
                    {
                        c.stop(&e);
                    }
                    c.surface = s;
                }
                c
            } else {
                if self.starts.load(Ordering::Relaxed) >= MAX_STARTS
                    || Arc::strong_count(&self.starts) > MAX_FRAMES
                {
                    continue;
                }
                let hidden = |c: &&Child| !c.surface.shown;
                if !s.shown && self.list.iter().chain(&next).filter(hidden).count() >= MAX_HIDDEN {
                    continue;
                }
                self.starts.fetch_add(1, Ordering::Relaxed);
                let reach = network::reach(owner, self.within);
                let mut open = || {
                    let mut source = Source::remote(target.clone(), settings.network)?;
                    source.within = Some(reach);
                    source.foreign = s.foreign;
                    source.referrer = (s.names_owner)
                        .then(|| network::introduce(owner, &target))
                        .flatten();
                    if let Some(kind) = &s.post {
                        let form = parent.request(owner, (Message::TakeForm(s.id), vec![]))?;
                        let (Message::Form, body) = form else {
                            return Err(invalid());
                        };
                        let from = source.referrer.clone();
                        let post = Post::new(kind.clone(), body, from).ok_or_else(invalid)?;
                        source.post = Some(post);
                    }
                    Child::open(owner, settings, &s, &source, &self.ancestors)
                };
                let (site, leaving) = open()
                    .inspect_err(|e| {
                        if settings.events {
                            eprintln!("iframe {} unavailable: {}", s.id, e);
                        }
                    })
                    .map_or((None, None), |(site, leaving)| (Some(site), leaving));
                Child {
                    target,
                    leaving,
                    activated: false,
                    site,
                    surface: s,
                    exposed: vec![],
                    stride: 0,
                    rows: 0,
                    children: Children {
                        within: Some(reach),
                        starts: Arc::clone(&self.starts),
                        ancestors: self
                            .ancestors
                            .iter()
                            .cloned()
                            .chain(std::iter::once(owner.origin().ascii_serialization()))
                            .collect(),
                        ..Default::default()
                    },
                    loaded: false,
                    inbox: vec![],
                    alive: false,
                }
            };
            if child.site.is_some() {
                match child.pump(owner, parent, settings) {
                    Ok((quiet, wake)) => {
                        self.changed |= !quiet;
                        self.next = self.next.into_iter().chain(wake).min();
                    }
                    Err(e) => child.stop(&e),
                }
            }
            // The broker supplies the real ancestor chain, never a renderer.
            // A sandboxed host cannot export a descendant with weaker flags.
            if child.surface.sandbox.is_none()
                && child.children.ancestors.len() < lode_ipc::MAX_ANCESTORS
                && let Some(site) = child.site.as_mut()
                && let Err(e) = (child.children).sync(site, &child.target, settings, scale)
            {
                child.stop(&e);
            }
            // The frames inside it have the same tab.
            self.tab = child.children.tab.take().or(self.tab.take());
            self.changed |= child.children.changed || child.alive != child.site.is_some();
            child.alive = child.site.is_some();
            self.next = self.next.into_iter().chain(child.children.next).min();
            next.push(child);
        }
        self.changed |= next.len() != shown;
        self.list = next;
        let focused = self.focused;
        if let Focus::Child(id) = self.focused {
            // Check on every pump, even before the next key. A parent
            // script may revoke focus but cannot redirect pending input.
            let (Message::Focused { id: current, .. }, _) =
                parent.request(owner, (Message::QueryFocus, vec![]))?
            else {
                return Err(invalid());
            };
            if current != Some(id) {
                self.blur_child();
                self.focused = Focus::Lost;
            } else if !self
                .list
                .iter()
                .any(|c| c.surface.id == id && !c.surface.inert && c.site.is_some())
            {
                self.blur(parent, owner)?;
                self.focused = Focus::Lost;
            }
        }
        self.changed |= self.focused != focused;
        Ok(())
    }
    pub(super) fn compose(
        &mut self,
        parent: &mut Site,
        owner: &Url,
        size: Size,
        frame: &mut Frame,
    ) -> io::Result<()> {
        self.canvas = Some(size);
        for c in &mut self.list {
            if c.surface.shown
                && c.site.is_some()
                && let Err(e) = c.draw(parent, owner, size, frame)
            {
                c.stop(&e);
            }
        }
        if self.list.iter().any(|c| {
            self.focused == Focus::Child(c.surface.id)
                && (c.surface.inert || !c.exposed.contains(&true))
        }) {
            self.blur(parent, owner)?;
            self.focused = Focus::Lost;
        }
        Ok(())
    }
    fn blur_child(&mut self) {
        if let Focus::Child(id) = self.focused
            && let Some(c) = self.list.iter_mut().find(|c| c.surface.id == id)
            && let Some(child) = c.site.as_mut()
            && let Err(e) = c.children.blur(child, &c.target)
        {
            c.stop(&e);
        }
    }
    fn blur(&mut self, site: &mut Site, url: &Url) -> io::Result<()> {
        self.blur_child();
        self.focused = Focus::Parent;
        control(site, url, Message::SetFocus(None))
    }

    /// Only a physical Tab may traverse the process tree. Each renderer
    /// decides its own order. A boundary continues the same traversal in
    /// the owner without dispatching a second keydown.
    fn tab(
        &mut self,
        site: &mut Site,
        url: &Url,
        forward: bool,
        input: Option<&Input>,
    ) -> io::Result<bool> {
        let mut next = input.map_or(Message::Advance(forward), |e| Message::Input(e.clone()));
        if let Focus::Child(id) = self.focused {
            let Some(c) = self.list.iter_mut().find(|c| c.surface.id == id) else {
                return Ok(false);
            };
            let Some(child) = c.site.as_mut() else {
                return Ok(false);
            };
            match c.children.tab(child, &c.target, forward, input) {
                Ok(false) => return Ok(false),
                Err(e) => {
                    c.stop(&e);
                    self.focused = Focus::Lost;
                    return Ok(false);
                }
                Ok(true) => {}
            }
            self.focused = Focus::Parent;
            next = Message::Advance(forward);
        }
        // A chain of slots with no stops must not spin on wraparound.
        for _ in 0..=self.list.len() {
            control(site, url, next)?;
            let (Message::Focused { id, exit }, _) =
                site.request(url, (Message::QueryFocus, vec![]))?
            else {
                return Err(invalid());
            };
            self.focused = Focus::Parent;
            if exit {
                return Ok(true);
            }
            let Some(id) = id else { return Ok(false) };
            if let Some(c) = self
                .list
                .iter_mut()
                .find(|c| c.surface.id == id && c.site.is_some())
                && let Some(canvas) = self.canvas
                && c.revealed(site, url, canvas)?
                && let Some(child) = c.site.as_mut()
            {
                match c.children.tab(child, &c.target, forward, None) {
                    Ok(false) => {
                        self.focused = Focus::Child(id);
                        return Ok(false);
                    }
                    Ok(true) => {}
                    Err(e) => c.stop(&e),
                }
            }
            next = Message::Advance(forward);
        }
        control(site, url, Message::SetFocus(None))?;
        Ok(false)
    }

    // Never ask a sibling, an unpressed frame, or an occluded proxy.
    // The press owner may claim its own drag only until physical release.
    fn capture(&mut self, site: &mut Site, url: &Url) -> io::Result<Option<Focus>> {
        match self.press {
            None => Ok(None),
            Some(Focus::Parent) => {
                let (Message::Captured(active), _) =
                    site.request(url, (Message::QueryCapture, vec![]))?
                else {
                    return Err(invalid());
                };
                Ok(active.then_some(Focus::Parent))
            }
            Some(Focus::Child(id)) => {
                let Some(c) = self.list.iter_mut().find(|c| {
                    c.surface.id == id
                        && c.surface.pointer
                        && !c.surface.inert
                        && c.exposed.contains(&true)
                }) else {
                    self.press = Some(Focus::Lost);
                    return Ok(self.press);
                };
                let Some(child) = c.site.as_mut() else {
                    return Ok(Some(Focus::Lost));
                };
                match c.children.capture(child, &c.target) {
                    Ok(None) => Ok(None),
                    Ok(Some(Focus::Lost)) => Ok(Some(Focus::Lost)),
                    Ok(Some(_)) => Ok(Some(Focus::Child(id))),
                    Err(e) => {
                        c.stop(&e);
                        Ok(Some(Focus::Lost))
                    }
                }
            }
            Some(Focus::Lost) => Ok(Some(Focus::Lost)),
        }
    }

    pub(super) fn parent_focused(&self) -> bool {
        self.focused == Focus::Parent
    }

    /// Follow the same broker-owned focus chain as a key press. On
    /// revocation discard the gesture instead of sending it to the owner.
    pub(super) fn clipboard(&mut self, packet: super::Packet) -> Vec<u8> {
        let Focus::Child(id) = self.focused else {
            return vec![];
        };
        let Some(c) = self
            .list
            .iter_mut()
            .find(|c| c.surface.id == id && !c.surface.inert && c.exposed.contains(&true))
        else {
            return vec![];
        };
        let Some(site) = c.site.as_mut() else {
            return vec![];
        };
        if !c.children.parent_focused() {
            return c.children.clipboard(packet);
        }
        match site.request(&c.target, packet) {
            Ok((Message::Update { .. }, bytes)) => bytes,
            other => {
                c.stop(&other.err().unwrap_or_else(invalid));
                vec![]
            }
        }
    }

    pub(super) fn route(&mut self, site: &mut Site, url: &Url, event: &Input) -> io::Result<bool> {
        if let Input::Key {
            key,
            modifiers,
            pressed: true,
        } = event
            && key == "Tab"
            && modifiers & !2 == 0
        {
            self.tab(site, url, modifiers & 2 == 0, Some(event))?;
            return Ok(true);
        }
        let mut id = match event {
            Input::Key { .. } | Input::Text(_) => match self.focused {
                Focus::Parent => return Ok(false),
                Focus::Child(id) => Some(id),
                Focus::Lost => return Ok(true),
            },
            Input::Leave => None,
            Input::Move(x, y) | Input::Wheel(x, y, ..) | Input::Button { x, y, .. } => self
                .list
                .iter()
                .find(|c| c.hit(*x, *y))
                .map(|c| c.surface.id),
        };
        let release = matches!(
            event,
            Input::Button {
                down: false,
                button: 0,
                ..
            }
        );
        if release || matches!(event, Input::Move(..)) {
            let capture = self.capture(site, url)?;
            if release {
                self.press = None;
            }
            match capture {
                Some(Focus::Lost) => return Ok(true),
                Some(Focus::Parent) => id = None,
                Some(Focus::Child(owner)) => id = Some(owner),
                None => {}
            }
        }
        if matches!(
            event,
            Input::Button {
                down: true,
                button: 0,
                ..
            }
        ) {
            self.press = Some(id.map_or(Focus::Parent, Focus::Child));
        }
        if matches!(event, Input::Button { down: true, .. }) {
            let next = id.map_or(Focus::Parent, Focus::Child);
            if self.focused != next {
                if matches!(self.focused, Focus::Child(_)) {
                    self.blur(site, url)?;
                }
                if id.is_some() {
                    control(site, url, Message::SetFocus(id))?;
                }
                self.focused = next;
            }
        }
        if matches!(event, Input::Move(..) | Input::Leave) && self.hover != id {
            if let Some(c) = self
                .list
                .iter_mut()
                .find(|c| Some(c.surface.id) == self.hover)
            {
                c.dispatch(Input::Leave);
            }
            self.hover = id;
        }
        let Some(c) = self.list.iter_mut().find(|c| Some(c.surface.id) == id) else {
            return Ok(id.is_some());
        };
        let mut input = event.clone();
        if let Input::Move(x, y) | Input::Wheel(x, y, ..) | Input::Button { x, y, .. } = &mut input
        {
            let scale = f64::from(c.surface.size.scale);
            let (u, v) = c.surface.local(
                (f64::from(*x) * scale).floor() + 0.5,
                (f64::from(*y) * scale).floor() + 0.5,
            );
            *x = (u / scale) as f32;
            *y = (v / scale) as f32;
        }
        c.dispatch(input);
        Ok(true)
    }
}

fn control(site: &mut Site, url: &Url, cmd: Message) -> io::Result<()> {
    let (Message::Update { .. }, _) = site.request(url, (cmd, vec![]))? else {
        return Err(invalid());
    };
    Ok(())
}

impl Child {
    fn dispatch(&mut self, input: Input) {
        let Some(site) = self.site.as_mut() else {
            return;
        };
        self.activated |= matches!(
            input,
            Input::Button { down: true, .. } | Input::Key { pressed: true, .. }
        );
        let routed = self.children.route(site, &self.target, &input);
        let sent = match routed {
            Ok(false) => self.command(Message::Input(input)).map(|_| ()),
            other => other.map(|_| ()),
        };
        if let Err(e) = sent {
            self.stop(&e);
        }
    }
}
