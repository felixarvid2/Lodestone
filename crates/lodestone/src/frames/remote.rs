//! Cross-process frame slots. A proxy never holds a child document or pixels.
use super::{FocusBy, FrameForm, NodeId, Owner, SyncCx, Url, next_id};
use crate::{
    Frame, ResourcePolicy, View,
    submit::Submission,
    windows::{WindowHandle, WindowTree},
};
use lode_net::{ReferrerPolicy, referrer::referrer_for_policy};
use std::{cell::Cell, sync::Arc};

/// Where a frame starts in a process of its own, and what the request for it says of who led there.
pub(super) struct Start {
    url: Url,
    names: bool,
    foreign: bool,
    post: Option<Submission>,
}

impl Start {
    /// `None` when `policy` leaves the frame of `owner` to this process. `led` is the document that
    /// leads to `url` and its Referrer Policy, `form` what it submits.
    pub(super) fn new(
        policy: Option<&Arc<dyn ResourcePolicy>>,
        owner: &Url,
        url: &Url,
        (source, referrer): &(Url, ReferrerPolicy),
        form: Option<&FrameForm>,
    ) -> Option<Self> {
        if !matches!(url.scheme(), "http" | "https")
            || url.origin() == owner.origin()
            || !policy?.isolate_frame(owner, url)
        {
            return None;
        }
        // The host knows the owner's origin and names no other.
        let foreign =
            source.origin() != owner.origin() || form.is_some_and(|f| f.origin.is_opaque());
        Some(Self {
            url: url.clone(),
            names: !foreign && referrer_for_policy(source, url, *referrer).is_some(),
            foreign,
            post: form.and_then(|f| f.body.clone()),
        })
    }
}

pub(super) struct Proxy {
    id: u64,
    start: Start,
    /// The type of the form's body, which itself is taken once.
    post: Option<String>,
    name: String,
    window: Option<WindowHandle>,
    pub(super) sandbox: Option<String>,
    scrolls: bool,
    pub(super) black: bool,
    /// The embedder has heard of it.
    reported: Cell<bool>,
}

impl Proxy {
    pub(super) fn new(
        start: Start,
        owner: &Owner<'_>,
        node: NodeId,
        el: &lode_dom::ElementData,
        cx: &SyncCx<'_>,
    ) -> Self {
        let flags = owner.sandbox.for_frame(el);
        let origin = if flags.active && !flags.same_origin {
            lode_net::Origin::opaque()
        } else {
            lode_net::Origin::of(&start.url)
        };
        let iframe_referrer_policy = crate::referrer::iframe_element_policy(el);
        let window = owner
            .window
            .zip(cx.env.windows.as_ref())
            .map(|(parent, tree)| {
                let handle = WindowTree::register(
                    tree,
                    Some((parent, node)),
                    iframe_referrer_policy,
                    (origin, start.url.clone()),
                );
                tree.borrow_mut().proxy(handle.id(), parent);
                handle
            });
        Self {
            id: next_id(),
            post: start.post.as_ref().map(|p| p.content_type.clone()),
            start,
            name: el.attr("name").unwrap_or_default().to_owned(),
            window,
            sandbox: el.attr("sandbox").map(str::to_owned),
            scrolls: super::scrolls(el),
            black: false,
            reported: Cell::new(false),
        }
    }

    fn frame(&self) -> RemoteFrame {
        self.reported.set(true);
        RemoteFrame {
            id: self.id,
            url: self.start.url.clone(),
            names_owner: self.start.names,
            foreign: self.start.foreign,
            post: self.post.clone(),
            name: self.name.clone(),
            sandbox: self.sandbox.clone(),
            scrolls: self.scrolls,
            shown: false,
            rect: crate::Rect::default(),
            linear: [1., 0., 0., 1.],
            pointer: false,
            inert: true,
        }
    }
}

/// A direct child whose response and script run in another renderer.
/// Coordinates are viewport CSS pixels. The id changes on replacement.
#[derive(Debug)]
pub struct RemoteFrame {
    pub id: u64,
    pub url: Url,
    /// The Referrer Policy lets the frame's request name its owner.
    pub names_owner: bool,
    /// What leads there is not a document of the owner's origin, or does not want to say so.
    pub foreign: bool,
    /// The type of the form's body that asks for the frame ([`View::take_remote_form`]).
    pub post: Option<String>,
    /// Its `window.name`.
    pub name: String,
    pub sandbox: Option<String>,
    /// Whether the user may scroll its document, by the `scrolling` the element had at the start.
    pub scrolls: bool,
    /// Whether it has a place on the page. Without one (`display: none`, no size) its document runs
    /// all the same, and `rect` is empty.
    pub shown: bool,
    pub rect: crate::Rect,
    pub linear: [f32; 4],
    pub pointer: bool,
    pub inert: bool,
}
impl super::FrameSet {
    pub(super) fn is_remote(&self, n: NodeId) -> bool {
        self.slots.get(&n).is_some_and(|s| s.remote.is_some())
    }

    fn mask(&mut self, id: u64, black: bool) -> Option<()> {
        self.slots
            .values_mut()
            .filter_map(|s| s.remote.as_mut())
            .find(|p| p.id == id)?
            .black = black;
        Some(())
    }

    fn surfaces(
        &self,
        doc: &lode_dom::Document,
        layout: &lode_layout::LayoutTree,
        boxes: &lode_dom::NodeMap<lode_layout::ScrollFrame>,
        spaces: &lode_dom::NodeMap<Option<crate::scroll::PaintSpace>>,
        // The layout is not that of the document now.
        dirty: bool,
        offset: impl Fn(NodeId) -> (f32, f32),
    ) -> Vec<RemoteFrame> {
        let mut frames = Vec::new();
        if !self.slots.values().any(|s| s.remote.is_some()) {
            return frames;
        }
        layout.for_each_box(|b, f| {
            let Some(node) = b.node else { return };
            let Some(slot) = self.slots.get(&node) else {
                return;
            };
            let Some(proxy) = &slot.remote else { return };
            let Some(info) = boxes.get(&node) else { return };
            if !slot.current(doc, node)
                || frames
                    .iter()
                    .any(|other: &RemoteFrame| other.id == proxy.id)
            {
                return;
            }
            let space = match spaces.get(&node) {
                Some(Some(space)) => *space,
                Some(None) => return,
                None if info.transformed => return,
                None => (lode_paint::Matrix::IDENTITY, false),
            };
            let (m, fixed) = space;
            if !m.is_paintable() || m.invert().is_none() {
                return;
            }
            let (x, y) = m.apply(
                (info.port.x + slot.inset.0).into(),
                (info.port.y + slot.inset.1).into(),
            );
            let (dx, dy) = if fixed { (0., 0.) } else { offset(node) };
            let mut rect = lode_layout::placed(b, f).content;
            rect.x = x as f32 + dx;
            rect.y = y as f32 + dy;
            if rect.width <= 0. || rect.height <= 0. {
                return;
            }
            frames.push(RemoteFrame {
                shown: true,
                rect,
                pointer: b.style.pointer_events.hits(),
                inert: doc.inert(node),
                linear: [m.a as f32, m.b as f32, m.c as f32, m.d as f32],
                ..proxy.frame()
            });
        });
        // Then those without a place, oldest first. One that is new may only wait for its layout.
        let mut rest: Vec<_> = (self.slots.iter())
            .filter(|(node, slot)| slot.current(doc, **node))
            .filter_map(|(_, slot)| slot.remote.as_ref())
            .filter(|p| p.reported.get() || !dirty)
            .filter(|p| frames.iter().all(|f| f.id != p.id))
            .collect();
        rest.sort_by_key(|p| p.id);
        frames.extend(rest.into_iter().map(Proxy::frame));
        frames
    }
}

impl crate::Page {
    fn delegated(&self) -> Option<(&lode_dom::Document, &super::FrameSet, Vec<NodeId>)> {
        if self.frame_env.outer_origins.is_none() {
            return Some((&self.document, &self.subframes, vec![]));
        }
        let (node, slot) = self.subframes.slots.iter().next()?;
        let frame = slot.doc.as_ref()?;
        Some((&frame.document, &frame.frames, vec![*node]))
    }
    fn paint_mask(&mut self, id: u64, black: bool, scroll: f32) -> Option<()> {
        if self.frame_env.outer_origins.is_some() {
            let frame = self.subframes.slots.values_mut().next()?.doc.as_mut()?;
            frame.frames.mask(id, black)?;
            frame.rebuild_paint();
        } else {
            self.subframes.mask(id, black)?;
        }
        self.rebuild_paint(scroll);
        Some(())
    }
}

impl View {
    /// Configure an inert embedding wrapper before loading. The broker supplies
    /// only the ancestors above the wrapper, which is the immediate parent.
    /// `referrer` is the page that led to the frame, when the frame may know it.
    pub fn configure_embedded(&mut self, ancestors: Vec<lode_net::Origin>, referrer: Option<Url>) {
        self.outer_origins = Some(ancestors);
        self.outer_referrer = referrer;
    }
    /// Enumerate the slots explicitly delegated by the embedder policy.
    pub fn remote_frames(&self) -> Vec<RemoteFrame> {
        let Some(page) = &self.page else {
            return vec![];
        };
        if self.outer_origins.is_none() {
            return page.subframes.surfaces(
                &page.document,
                &page.layout,
                &page.frame_boxes,
                &page.region_spaces,
                page.dirty.needs_layout(),
                |node| {
                    (
                        0.,
                        page.sticky_of(node).map_or(0., |s| s.at(self.scroll_y)) - self.scroll_y,
                    )
                },
            );
        }
        let Some(frame) = page
            .subframes
            .slots
            .values()
            .next()
            .and_then(|s| s.doc.as_ref())
        else {
            return vec![];
        };
        if frame.frames.is_empty() {
            return vec![];
        }
        frame.with_paint_tree(|tree| {
            let nodes = frame.frames.nodes().collect();
            let boxes = lode_layout::box_frames(tree, &nodes);
            let spaces = crate::scroll::paint_spaces(tree, &nodes);
            frame.frames.surfaces(
                &frame.document,
                tree,
                &boxes,
                &spaces,
                frame.dirty.needs_layout(),
                |_| (-frame.scroll_x, -frame.scroll_y),
            )
        })
    }

    /// The broker compares this black pass to the ordinary white placeholder.
    pub fn remote_mask(&mut self, id: u64) -> Option<Frame> {
        self.page.as_mut()?.paint_mask(id, true, self.scroll_y)?;
        let frame = self.render();
        self.page.as_mut()?.paint_mask(id, false, self.scroll_y)?;
        Some(frame)
    }

    /// A broker-created wrapper places its only iframe at (0,0), filling
    /// the viewport. Its renderer can therefore use local coordinates even
    /// while a captured pointer is outside the viewport.
    pub(crate) fn embedded_capture(&self) -> Option<(NodeId, NodeId)> {
        self.outer_origins.as_ref()?;
        let page = self.page.as_ref()?;
        let (node, slot) = page.subframes.slots.iter().next()?;
        let frame = slot.doc.as_ref()?;
        let target = frame.script.as_ref()?.mouse_capture()?;
        (slot.current(&page.document, *node)
            && frame
                .document
                .is_inclusive_ancestor(frame.document.root(), target))
        .then_some((*node, target))
    }

    /// The broker may query capture only along the current press route.
    pub fn remote_mouse_capture(&self) -> bool {
        self.embedded_capture().is_some()
            || self.page.as_ref().is_some_and(|page| {
                page.script
                    .as_ref()
                    .and_then(|s| s.el.as_ref())
                    .and_then(|el| el.js().pointer_override(1))
                    .is_some_and(|n| page.document.is_inclusive_ancestor(page.document.root(), n))
            })
    }

    /// Select a delegated slot on a broker-routed press, or blur the outgoing view.
    pub fn select_remote(&mut self, id: Option<u64>) -> Option<()> {
        self.focus_exit = false;
        if let Some(id) = id {
            let (doc, slots, path) = self.page.as_ref()?.delegated()?;
            let (&node, _) = slots.slots.iter().find(|(node, s)| {
                s.current(doc, **node) && s.remote.as_ref().is_some_and(|p| p.id == id)
            })?;
            self.focus_stop(&super::TabStop {
                path,
                node,
                rect: Default::default(),
            });
        } else {
            self.set_focus(None, FocusBy::Script(None));
        }
        Some(())
    }
    /// Continue a user Tab traversal without synthesizing another keydown.
    pub fn advance_remote(&mut self, forward: bool) {
        self.move_focus(forward);
    }
    /// Return a local slot ID only, never a document or a foreign focus target.
    pub fn remote_focus(&mut self) -> (Option<u64>, bool) {
        let exit = std::mem::take(&mut self.focus_exit);
        let remote = self.focused_position().and_then(|(path, node)| {
            let (doc, slots, expected) = self.page.as_ref()?.delegated()?;
            let slot = slots.slots.get(&node)?;
            (path == expected && slot.current(doc, node)).then_some(slot.remote.as_ref()?.id)
        });
        (remote, exit)
    }

    /// Bind the one child of a broker-created container to its remote parent: a document that
    /// committed through the normal `FrameDoc` loader, at `target` or another page of its origin.
    /// The surrounding broker and network service keep their origin lock.
    pub fn bind_embedded_origin(&mut self, target: &Url) -> Option<u64> {
        let page = self.page.as_ref()?;
        let (node, slot) = page.subframes.slots.iter().next()?;
        let frame = slot.doc.as_ref()?;
        if page.subframes.slots.len() != 1
            || !slot.current(&page.document, *node)
            || (frame.url != *target
                && !(self.outer_origins.is_some()
                    && matches!(frame.url.scheme(), "http" | "https")
                    && frame.url.origin() == target.origin()))
        {
            return None;
        }
        if let Some((parent, child)) = page.window.as_ref().zip(frame.window.as_ref()) {
            self.windows.borrow_mut().proxy(parent.id(), child.id());
        }
        Some(frame.sheet_generation)
    }

    /// A detached or replaced document loses the entire host binding,
    /// including the right to supply pixels or receive input.
    pub fn embedded_frame_current(&self, id: u64) -> bool {
        self.page.as_ref().is_some_and(|page| {
            page.subframes
                .slots
                .iter()
                .next()
                .is_some_and(|(node, slot)| {
                    slot.doc
                        .as_ref()
                        .is_some_and(|frame| frame.sheet_generation == id)
                        && slot.current(&page.document, *node)
                })
        })
    }

    /// Deliver only to the same committed child, dropping stale generations.
    pub fn embedded_messages(&self, id: u64, input: &[String]) -> Option<(bool, Vec<String>)> {
        let page = self.page.as_ref()?;
        let (node, slot) = page.subframes.slots.iter().next()?;
        let doc = slot.doc.as_ref()?;
        if doc.sheet_generation != id || !slot.current(&page.document, *node) {
            return None;
        }
        match &page.window {
            None => Some((true, vec![])),
            Some(parent) => Some((
                doc.notified,
                self.windows.borrow_mut().exchange(parent.id(), input)?,
            )),
        }
    }

    /// The delegated slot `id` with its proxy.
    fn proxy(&mut self, id: u64) -> Option<&mut Proxy> {
        let page = self.page.as_mut()?;
        let (doc, slots) = if page.frame_env.outer_origins.is_some() {
            let frame = page.subframes.slots.values_mut().next()?.doc.as_mut()?;
            (&frame.document, &mut frame.frames)
        } else {
            (&page.document, &mut page.subframes)
        };
        let (node, slot) = slots
            .slots
            .iter_mut()
            .find(|(_, s)| s.remote.as_ref().is_some_and(|p| p.id == id))?;
        if !slot.current(doc, *node) {
            return None;
        }
        slot.remote.as_mut()
    }

    /// The body of the form that asks for the slot's first document. It is sent once.
    pub fn take_remote_form(&mut self, id: u64) -> Option<Vec<u8>> {
        Some(self.proxy(id)?.start.post.take()?.body)
    }

    /// The document in the slot goes on to `origin`: whether the owner's policy lets it. From then
    /// on messages come from there, and go there only when they name it. Those that wait were for
    /// the document before. A redirect of any allowed server can lead to all paths of `origin`, so
    /// CSP counts none, and the owner does not learn which it is.
    pub fn remote_moves(&mut self, id: u64, origin: &Url) -> Option<bool> {
        let window = self.proxy(id)?.window.as_ref().map(|w| w.id());
        let page = self.page.as_ref()?;
        let (policy, owner) = if page.frame_env.outer_origins.is_some() {
            let frame = page.subframes.slots.values().next()?.doc.as_ref()?;
            (&frame.policy, (&frame.origin_url, &frame.origin))
        } else {
            (&page.policy, (&page.url, &page.origin))
        };
        if !super::policy_allows(policy.as_ref(), owner, origin, true) {
            return Some(false);
        }
        if let Some(window) = window {
            self.windows.borrow_mut().rehome(window, origin);
        }
        Some(true)
    }

    /// Fires the iframe's `load` event when a document in it has `loaded`, and authenticates
    /// inbound data by the origin of the proxy, never by one that the data names.
    pub fn remote_messages(
        &mut self,
        id: u64,
        loaded: bool,
        input: &[String],
    ) -> Option<Vec<String>> {
        let Some(handle) = &self.proxy(id)?.window else {
            return Some(vec![]);
        };
        if loaded {
            handle.iframe_loaded();
        }
        let handle = handle.id();
        self.windows.borrow_mut().exchange(handle, input)
    }
}
