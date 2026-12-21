//! Broker-owned remote surfaces. A child pipe never reaches a sibling or
//! the parent renderer. The latter gets neither pixels nor response bytes.
use super::{Settings, Site, Source, invalid, network};
use lode_ipc::{Input, Message, Size, Surface};
use lodestone::{Frame, Url};
use std::io;

#[derive(Default)]
pub(super) struct Children {
    list: Vec<Child>,
    focused: Focus,
    hover: Option<u64>,
    starts: usize,
}
// Do not redirect typing to another origin when a focused surface
// disappears, fails, or becomes fully covered. Require a fresh click.
#[derive(Default, PartialEq)]
enum Focus {
    #[default]
    Parent,
    Child(u64),
    Lost,
}
struct Child {
    surface: Surface,
    target: Url,
    site: Option<Site>,
    exposed: Vec<bool>,
}
fn letters(
    site: &mut Site,
    url: &Url,
    id: u64,
    loaded: bool,
    mail: Vec<String>,
) -> io::Result<(bool, Vec<String>)> {
    let (Message::Letters { loaded, mail }, _) =
        site.request(url, (Message::Exchange { id, loaded, mail }, vec![]))?
    else {
        return Err(invalid());
    };
    Ok((loaded, mail))
}

impl Child {
    fn open(owner: &Url, settings: &Settings, surface: &Surface, target: &Url) -> io::Result<Site> {
        let source = Source::remote(target.clone(), settings.network)?;
        let mut site = Site::start(&source, settings)?;
        // Give the child only the embedding origin. The original path,
        // query, DOM and any parent capabilities stay in the top renderer.
        let msg = Message::Open {
            url: format!("{}/", owner.origin().ascii_serialization()),
            size: surface.size,
            local: false,
            remote: false,
            container: Some(surface.clone()),
            scripts: settings.scripts,
            full: false,
            events: false,
            window: settings.window,
        };
        let (Message::Update { .. }, _) = site.request(target, (msg, vec![]))? else {
            return Err(invalid());
        };
        if settings.events {
            eprintln!("iframe {} renderer pid: {}", surface.id, site.renderer.id());
        }
        Ok(site)
    }
    fn command(&mut self, cmd: Message) -> io::Result<()> {
        let site = self.site.as_mut().ok_or_else(invalid)?;
        let (Message::Update { .. }, _) = site.request(&self.target, (cmd, vec![]))? else {
            return Err(invalid());
        };
        Ok(())
    }
    fn disable(&mut self) {
        self.site = None;
        self.exposed.clear();
    }
    fn pump(&mut self, owner: &Url, parent: &mut Site) -> io::Result<()> {
        let id = self.surface.id;
        let (_, mail) = letters(parent, owner, id, false, vec![])?;
        let site = self.site.as_mut().ok_or_else(invalid)?;
        let (loaded, reply) = letters(site, &self.target, 0, false, mail)?;
        if loaded || !reply.is_empty() {
            letters(parent, owner, id, loaded, reply)?;
        }
        self.command(Message::Tick)
    }
    fn hit(&self, x: f32, y: f32) -> bool {
        let s = &self.surface;
        let px = (x * s.size.scale).floor() as i64;
        let py = (y * s.size.scale).floor() as i64;
        let (x, y) = (
            px.saturating_sub(i64::from(s.x)),
            py.saturating_sub(i64::from(s.y)),
        );
        x >= 0
            && y >= 0
            && x < i64::from(s.size.width)
            && y < i64::from(s.size.height)
            && self
                .exposed
                .get(y as usize * s.size.width as usize + x as usize)
                == Some(&true)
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
        let (Message::Frame(canvas), mask) =
            parent.request(owner, (Message::Mask(s.id), vec![]))?
        else {
            return Err(invalid());
        };
        if canvas != size {
            return Err(invalid());
        }
        self.exposed.clear();
        self.exposed.resize(rgba.len() / 4, false);
        for (i, pixel) in rgba.chunks_exact(4).enumerate() {
            let x = s.x + (i % s.size.width as usize) as i32;
            let y = s.y + (i / s.size.width as usize) as i32;
            if x < 0 || y < 0 || x >= frame.width as i32 || y >= frame.height as i32 {
                continue;
            }
            let j = 4 * (y as usize * frame.width as usize + x as usize);
            // Require a completely visible placeholder. Rounded clips, opaque
            // siblings and covered input regions stay owned by the parent.
            if frame.rgba[j..j + 4] == [255, 255, 255, 255] && mask[j..j + 4] == [0, 0, 0, 255] {
                frame.rgba[j..j + 4].copy_from_slice(pixel);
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
    ) -> io::Result<()> {
        let (Message::Surfaces(list), _) = parent.request(owner, (Message::Survey, vec![]))? else {
            return Err(invalid());
        };
        // Retire removed renderers before starting any replacement.
        self.list
            .retain(|c| list.iter().any(|s| s.id == c.surface.id));
        let mut next = Vec::<Child>::new();
        for s in list {
            if s.size.scale != settings.size.scale || next.iter().any(|c| c.surface.id == s.id) {
                return Err(invalid());
            }
            let target = Url::parse(&s.url).map_err(|_| invalid())?;
            if !network::can_frame(owner, &target) {
                continue;
            }
            let mut child = if let Some(i) = self.list.iter().position(|c| c.surface.id == s.id) {
                let mut c = self.list.swap_remove(i);
                if c.target != target || c.surface.sandbox != s.sandbox {
                    return Err(invalid());
                }
                if c.surface != s {
                    c.exposed.clear();
                    if c.surface.size != s.size && c.command(Message::Resize(s.size)).is_err() {
                        c.disable();
                    }
                    c.surface = s;
                }
                c
            } else {
                if self.starts >= 16 {
                    continue;
                }
                self.starts += 1;
                let site = Child::open(owner, settings, &s, &target)
                    .inspect_err(|e| {
                        if settings.events {
                            eprintln!("iframe {} unavailable: {}", s.id, e);
                        }
                    })
                    .ok();
                Child {
                    target,
                    site,
                    surface: s,
                    exposed: vec![],
                }
            };
            if child.site.is_some() && child.pump(owner, parent).is_err() {
                child.disable();
            }
            next.push(child);
        }
        self.list = next;
        if let Focus::Child(id) = self.focused
            && !self
                .list
                .iter()
                .any(|c| c.surface.id == id && c.site.is_some())
        {
            self.focused = Focus::Lost;
        }
        Ok(())
    }
    pub(super) fn compose(
        &mut self,
        parent: &mut Site,
        owner: &Url,
        size: Size,
        frame: &mut Frame,
    ) -> io::Result<()> {
        for c in &mut self.list {
            if c.site.is_some() && c.draw(parent, owner, size, frame).is_err() {
                c.disable();
            }
            if self.focused == Focus::Child(c.surface.id) && !c.exposed.contains(&true) {
                self.focused = Focus::Lost;
            }
        }
        Ok(())
    }
    pub(super) fn route(&mut self, event: &Input) -> bool {
        let id = match event {
            Input::Key { .. } | Input::Text(_) => match self.focused {
                Focus::Parent => return false,
                Focus::Child(id) => Some(id),
                Focus::Lost => return true,
            },
            Input::Leave => None,
            Input::Move(x, y) | Input::Wheel(x, y, ..) | Input::Button { x, y, .. } => self
                .list
                .iter()
                .find(|c| c.hit(*x, *y))
                .map(|c| c.surface.id),
        };
        if matches!(event, Input::Button { down: true, .. }) {
            self.focused = id.map_or(Focus::Parent, Focus::Child);
        }
        if matches!(event, Input::Move(..) | Input::Leave) && self.hover != id {
            if let Some(c) = self
                .list
                .iter_mut()
                .find(|c| Some(c.surface.id) == self.hover)
            {
                let _ = c.command(Message::Input(Input::Leave));
            }
            self.hover = id;
        }
        let Some(c) = self.list.iter_mut().find(|c| Some(c.surface.id) == id) else {
            return false;
        };
        let mut input = event.clone();
        if let Input::Move(x, y) | Input::Wheel(x, y, ..) | Input::Button { x, y, .. } = &mut input
        {
            *x -= c.surface.x as f32 / c.surface.size.scale;
            *y -= c.surface.y as f32 / c.surface.size.scale;
        }
        if c.command(Message::Input(input)).is_err() {
            c.disable();
        }
        true
    }
}
