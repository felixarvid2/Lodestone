//! Cross-process frame slots. A proxy never holds a child document or pixels.
use super::{NodeId, Owner, SyncCx, Url, next_id};
use crate::{
    Frame, View,
    windows::{WindowHandle, WindowTree},
};

pub(super) struct Proxy {
    id: u64,
    url: Url,
    window: Option<WindowHandle>,
    pub(super) sandbox: Option<String>,
    pub(super) black: bool,
    notified: bool,
}

impl Proxy {
    pub(super) fn new(
        url: Url,
        owner: &Owner<'_>,
        node: NodeId,
        el: &lode_dom::ElementData,
        cx: &SyncCx<'_>,
    ) -> Self {
        let flags = owner.sandbox.for_frame(el);
        let origin = if flags.active && !flags.same_origin {
            lode_net::Origin::opaque()
        } else {
            lode_net::Origin::of(&url)
        };
        let window = owner
            .window
            .zip(cx.env.windows.as_ref())
            .map(|(parent, tree)| {
                let handle = WindowTree::register(tree, Some((parent, node)), origin);
                tree.borrow_mut().proxy(handle.id(), parent);
                handle
            });
        Self {
            id: next_id(),
            url,
            window,
            sandbox: el.attr("sandbox").map(str::to_owned),
            black: false,
            notified: false,
        }
    }
}

/// A direct child whose response and script run in another renderer.
/// Coordinates are viewport CSS pixels. The id changes on replacement.
#[derive(Debug)]
pub struct RemoteFrame {
    pub id: u64,
    pub url: Url,
    pub sandbox: Option<String>,
    pub rect: crate::Rect,
}
impl View {
    /// Enumerate the slots explicitly delegated by the embedder policy.
    pub fn remote_frames(&self) -> Vec<RemoteFrame> {
        let Some(page) = &self.page else {
            return Vec::new();
        };
        let mut frames = Vec::new();
        if !page.subframes.slots.values().any(|s| s.remote.is_some()) {
            return frames;
        }
        page.layout.for_each_box(|b, f| {
            let Some(node) = b.node else { return };
            let Some(slot) = page.subframes.slots.get(&node) else {
                return;
            };
            let Some(proxy) = &slot.remote else { return };
            if !slot.current(&page.document, node) {
                return;
            }
            let Some(info) = page.frame_boxes.get(&node) else {
                return;
            };
            if info.transformed
                || frames
                    .iter()
                    .any(|other: &RemoteFrame| other.id == proxy.id)
            {
                return;
            }
            let mut rect = lode_layout::placed(b, f).content;
            rect.x = info.port.x + slot.inset.0;
            rect.y = info.port.y + slot.inset.1;
            if page.in_fixed(node) {
                let Some(Some((matrix, true))) = page.region_spaces.get(&node) else {
                    return;
                };
                let Some(bounds) = matrix.bounds_rect(rect) else {
                    return;
                };
                rect = bounds;
            } else {
                rect.y += page.sticky_of(node).map_or(0., |s| s.at(self.scroll_y)) - self.scroll_y;
            }
            frames.push(RemoteFrame {
                id: proxy.id,
                url: proxy.url.clone(),
                sandbox: proxy.sandbox.clone(),
                rect,
            });
        });
        frames
    }

    /// The broker compares this black pass to the ordinary white placeholder.
    /// Only fully exposed pixels are eligible for replacement. No foreign pixels
    /// are ever imported, even temporarily, into this View.
    pub fn remote_mask(&mut self, id: u64) -> Option<Frame> {
        let page = self.page.as_mut()?;
        page.subframes
            .slots
            .values_mut()
            .filter_map(|s| s.remote.as_mut())
            .find(|p| p.id == id)?
            .black = true;
        page.rebuild_paint(self.scroll_y);
        let frame = self.render();
        let page = self.page.as_mut()?;
        page.subframes
            .slots
            .values_mut()
            .filter_map(|s| s.remote.as_mut())
            .find(|p| p.id == id)?
            .black = false;
        page.rebuild_paint(self.scroll_y);
        Some(frame)
    }

    /// Bind the one child of a broker-created container to its remote parent.
    /// The child must have committed through the normal FrameDoc loader.
    pub fn bind_embedded_frame(&mut self, target: &Url) -> Option<u64> {
        let page = self.page.as_ref()?;
        let frame = page.subframes.slots.values().next()?.doc.as_ref()?;
        if page.subframes.slots.len() != 1 || frame.url != *target {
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

    /// Complete a load once, and authenticate inbound data by the proxy
    /// registered at navigation time rather than an origin from IPC.
    pub fn remote_messages(
        &mut self,
        id: u64,
        loaded: bool,
        input: &[String],
    ) -> Option<Vec<String>> {
        let page = self.page.as_mut()?;
        let (node, slot) = page
            .subframes
            .slots
            .iter_mut()
            .find(|(_, s)| s.remote.as_ref().is_some_and(|p| p.id == id))?;
        if !slot.current(&page.document, *node) {
            return None;
        }
        let proxy = slot.remote.as_mut()?;
        let Some(handle) = &proxy.window else {
            return Some(vec![]);
        };
        if loaded && !proxy.notified {
            handle.iframe_loaded();
            proxy.notified = true;
        }
        self.windows.borrow_mut().exchange(handle.id(), input)
    }
}
