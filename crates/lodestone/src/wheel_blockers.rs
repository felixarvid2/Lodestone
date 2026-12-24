//! Where a script listener may cancel a wheel.
//!
//! A compositor scrolls the page before the page sees the wheel, so it must leave a wheel to the
//! view where a listener may call `preventDefault()`. A listener of an element only sees the
//! wheels over that element and what is in it: these places are wheel regions
//! ([`Page::wheel_regions`]) like the boxes that take a wheel themselves, and the page scrolls on
//! the compositor everywhere else. A listener of `window`, the document, its root element or its
//! body sees them all.

use std::collections::{HashMap, HashSet};

use lode_dom::NodeId;
use lode_layout::{Rect, ScrollFrame};

use crate::Page;
use crate::scroll::RegionSpace;

/// Most nodes in and around the elements with such listeners; a page with more is scrolled by
/// the view.
const MAX_NODES: usize = 8192;

/// The elements whose listeners may cancel a wheel, as of the last paint.
#[derive(Default)]
pub(crate) struct WheelBlockers {
    nodes: Vec<NodeId>,
    /// The boxes of the elements, of what is in them and of what is around them.
    boxes: HashMap<NodeId, ScrollFrame>,
}

impl WheelBlockers {
    pub(crate) fn nodes(&self) -> &[NodeId] {
        &self.nodes
    }

    pub(crate) fn boxes(&self) -> &HashMap<NodeId, ScrollFrame> {
        &self.boxes
    }

    pub(crate) fn place(&mut self, boxes: HashMap<NodeId, ScrollFrame>) {
        self.boxes = boxes;
    }
}

impl Page {
    /// The elements whose script listeners may cancel a wheel now; `None` when one sees every
    /// wheel.
    fn wheel_listeners(&self) -> Option<Vec<NodeId>> {
        self.script
            .as_ref()
            .map_or(Some(Vec::new()), |s| s.wheel_blockers(&self.document))
    }

    /// Whether the last paint knows every element whose listeners may cancel a wheel: then
    /// [`wheel_regions`](Self::wheel_regions) has their places.
    pub(crate) fn wheel_listeners_placed(&self) -> bool {
        self.wheel_listeners()
            .is_some_and(|now| now.iter().all(|n| self.wheel_blockers.nodes.contains(n)))
    }

    /// Notes these elements for the paint that begins, and gives the nodes whose boxes it needs.
    pub(crate) fn note_wheel_listeners(&mut self) -> HashSet<NodeId> {
        let nodes = self.wheel_listeners().unwrap_or_default();
        let mut parts = HashSet::new();
        for &n in &nodes {
            parts.extend(self.document.flat_descendants(n).take(MAX_NODES));
            parts.extend(self.document.flat_ancestors(n));
            if parts.len() >= MAX_NODES {
                self.wheel_blockers = WheelBlockers::default();
                return HashSet::new();
            }
        }
        self.wheel_blockers = WheelBlockers {
            nodes,
            boxes: HashMap::new(),
        };
        parts
    }

    /// Whether `node` is one of these elements or in one.
    pub(crate) fn in_wheel_blocker(&self, node: NodeId) -> bool {
        !self.wheel_blockers.nodes.is_empty()
            && std::iter::once(node)
                .chain(self.document.flat_ancestors(node))
                .any(|n| self.wheel_blockers.nodes.contains(&n))
    }

    /// The regions of these elements: for each, what holds its box and the boxes in it that a
    /// pointer can hit, once for each space they are in. `None` when a box cannot be placed.
    pub(crate) fn blocker_regions(&self) -> Option<Vec<(Rect, RegionSpace)>> {
        let mut out = Vec::new();
        for &n in &self.wheel_blockers.nodes {
            let hidden = std::iter::once(n)
                .chain(self.document.flat_ancestors(n))
                .any(|a| {
                    self.styles
                        .get(a)
                        .is_some_and(|s| s.display == lode_css::Display::None)
                });
            if hidden {
                continue;
            }
            let boxes = &self.wheel_blockers.boxes;
            // An inline element has no box: what it holds is in the box around it.
            let around = std::iter::once(n)
                .chain(self.document.flat_ancestors(n))
                .find(|a| boxes.contains_key(a));
            let inside = self.document.flat_descendants(n).filter(|&d| {
                d != n
                    && self.styles.get(d).is_some_and(|s| {
                        s.visibility == lode_css::Visibility::Visible && s.pointer_events.hits()
                    })
            });
            let first = out.len();
            for part in around.into_iter().chain(inside) {
                let Some(f) = boxes.get(&part) else { continue };
                let (r, space) = self.region_of(part, f)?;
                if !(r.width > 0.0 && r.height > 0.0) {
                    continue;
                }
                let known = out[first..]
                    .iter_mut()
                    .find(|(_, s): &&mut (Rect, RegionSpace)| *s == space);
                match known {
                    Some((all, _)) => *all = union(*all, r),
                    None => out.push((r, space)),
                }
            }
        }
        Some(out)
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect {
        x,
        y,
        width: (a.x + a.width).max(b.x + b.width) - x,
        height: (a.y + a.height).max(b.y + b.height) - y,
    }
}
