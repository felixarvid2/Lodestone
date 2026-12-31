//! Coalesced, interruptible animation, driven only by the view's pump clock.
use crate::View;
use lode_dom::{NodeId, NodeMap};
use std::time::Instant;

type Point = (f32, f32);
struct Motion {
    node: Option<NodeId>,
    target: Point,
    start: Option<(Instant, Point)>,
    /// A page glide the compositor performs ([`Scrolls::glide`]): the view only waits for the
    /// offsets it adopts to reach the target, for `scrollend`.
    handed: bool,
    /// Whether the scroll is a relative one (`scrollBy`), for `scroll-state(scrolled)`.
    relative: bool,
}

/// How long the view waits for a compositor to bring the page to a handed glide's target
/// before it lets the glide go (a wheel since may have sent the page elsewhere).
const HANDED_WAIT: f32 = 1.0;

/// How long the view waits for a compositor to start a handed glide before it performs the
/// glide itself (the compositor's scene may have no layer for the box).
const UNMOVED_WAIT: f32 = 0.5;

#[derive(Default)]
pub(crate) struct Scrolls {
    motions: Vec<Motion>,
    pub(crate) ending: Vec<Option<NodeId>>,
    /// Whether a smooth scroll of the page goes to a compositor
    /// ([`View::set_compositor_glides`], while the page may scroll there).
    pub(crate) handoff: bool,
    /// The last page glide handed to the compositor: a count from 1 and the target offset
    /// (CSS px).
    pub(crate) glide: Option<(u64, f32)>,
    /// The scroll containers whose smooth scrolls go to a compositor: their scroll layer's
    /// node and its greatest offsets (CSS px), from the last paint while the page may scroll
    /// there.
    pub(crate) handoff_boxes: NodeMap<(NodeId, f32, f32)>,
    /// The last box glide handed to the compositor: a count from 1, the scroll layer's node
    /// and the target offset (CSS px).
    pub(crate) box_glide: Option<(u64, NodeId, Point)>,
}
impl Scrolls {
    /// A smooth scroll of the page (`node` `None`) or a box to `target`; `false` when it
    /// happens at once instead. With `fits` (a box that may glide on a compositor, see
    /// [`Scrolls::box_fits`]) a box's glide goes to the compositor.
    pub(crate) fn request(
        &mut self,
        node: Option<NodeId>,
        smooth: bool,
        target: Point,
        fits: bool,
        relative: bool,
    ) -> bool {
        self.motions.retain(|m| m.node != node);
        if !smooth || self.motions.len() >= 32 {
            return false;
        }
        let handed = match node {
            None => self.handoff && fits,
            // The compositor glides one box at a time.
            Some(id) => {
                fits && !self
                    .motions
                    .iter()
                    .any(|m| m.handed && m.node.is_some_and(|n| n != id))
            }
        };
        if handed {
            match node.and_then(|id| self.handoff_boxes.get(&id)) {
                None => {
                    let count = self.glide.map_or(1, |(n, _)| n.wrapping_add(1));
                    self.glide = Some((count, target.1));
                }
                Some(&(layer, _, _)) => {
                    let count = self.box_glide.map_or(1, |(n, ..)| n.wrapping_add(1));
                    self.box_glide = Some((count, layer, target));
                }
            }
        }
        self.motions.push(Motion {
            node,
            target,
            start: None,
            handed,
            relative,
        });
        true
    }
    pub(crate) fn active(&self) -> bool {
        !self.motions.is_empty()
    }
    pub(crate) fn cancel(&mut self) {
        self.motions.clear()
    }
    /// Stops a smooth scroll of `node` (`None` for the page) when one is running: a re-snap
    /// after layout is immediate.
    pub(crate) fn cancel_key(&mut self, node: Option<NodeId>) {
        self.motions.retain(|m| m.node != node);
    }
    /// Whether a smooth scroll of box `id` from `current` to `to` (clamped to its scrollable
    /// overflow) may go to a compositor: it is a scroll layer of the last paint, and on an axis
    /// the user cannot scroll (where the compositor does not move it) it stays.
    pub(crate) fn box_fits(&self, id: NodeId, current: Point, to: Point) -> bool {
        self.handoff_boxes
            .get(&id)
            .is_some_and(|&(_, max_x, max_y)| {
                (max_x > 0. || to.0 == current.0) && (max_y > 0. || to.1 == current.1)
            })
    }
    /// Stops the glides the view performs, not one it handed to the compositor (whose
    /// offsets it is adopting).
    pub(crate) fn cancel_own(&mut self) {
        self.motions.retain(|m| m.handed)
    }
    pub(crate) fn events(
        &mut self,
        changed: impl Iterator<Item = Option<NodeId>>,
    ) -> Vec<Option<NodeId>> {
        let mut end = Vec::new();
        for n in changed {
            if !self.ending.contains(&n) && self.ending.len() < 256 {
                self.ending.push(n)
            }
        }
        self.ending.retain(|n| {
            if self.motions.iter().any(|m| m.node == *n) {
                true
            } else {
                end.push(*n);
                false
            }
        });
        end
    }
}
impl View {
    pub(crate) fn animate_scroll(&mut self, now: Instant) {
        let Some(p) = self
            .page
            .as_mut()
            .filter(|p| !self.hidden && p.smooth.active())
        else {
            return;
        };
        let mut motions = std::mem::take(&mut p.smooth.motions);
        let mut changed = false;
        motions.retain_mut(|m| {
            let (current, to) = if let Some(id) = m.node {
                let Some(c) = p.scrollers.get(&id) else {
                    return false;
                };
                (p.offset(id), c.clamp(m.target))
            } else {
                (
                    (p.scroll_x, self.scroll_y),
                    (
                        m.target.0.clamp(0., p.max_scroll_x()),
                        m.target.1.clamp(
                            0.,
                            lode_layout::scroll_range(
                                p.layout.document_height,
                                p.layout.viewport.height,
                            ),
                        ),
                    ),
                )
            };
            if m.handed {
                let (start, from) = *m.start.get_or_insert((now, current));
                let waited = now.saturating_duration_since(start).as_secs_f32();
                let still = match m.node {
                    None => p.smooth.handoff,
                    Some(id) => p.smooth.handoff_boxes.contains_key(&id),
                };
                if !still || (current == from && waited >= UNMOVED_WAIT) {
                    // It may no longer scroll on the compositor (the last paint said so), or
                    // the compositor did not start: the view glides it from here after all.
                    m.handed = false;
                    m.start = None;
                } else {
                    // The compositor glides; done once the view has adopted the target.
                    // Within a pixel: the compositor glides in whole device pixels.
                    return ((current.0 - to.0).abs() >= 1.0 || (current.1 - to.1).abs() >= 1.0)
                        && waited < HANDED_WAIT;
                }
            }
            let (start, from) = *m.start.get_or_insert((now, current));
            let t = (now.saturating_duration_since(start).as_secs_f32() / 0.25).min(1.);
            let f = t * t * (3. - 2. * t);
            let value = if t == 1. {
                to
            } else {
                (from.0 + f * (to.0 - from.0), from.1 + f * (to.1 - from.1))
            };
            if current != value {
                changed = true;
                if let Some(id) = m.node {
                    if m.relative {
                        p.set_offset_relative(id, value);
                    } else {
                        p.set_offset(id, value);
                    }
                } else {
                    let before = (p.scroll_x, self.scroll_y);
                    p.scroll_x = value.0;
                    self.scroll_y = value.1;
                    if m.relative {
                        let root = p.document.document_element();
                        crate::scroll::note_relative_scroll(
                            &mut p.scroll_dirs,
                            root,
                            before,
                            (p.scroll_x, self.scroll_y),
                        );
                    }
                }
                if p.author.iter().any(|s| s.has_scroll_state_queries()) {
                    p.dirty.restyle_all();
                }
            }
            t < 1. && current != to
        });
        p.smooth.motions = motions;
        if changed {
            p.rebuild_paint(self.scroll_y);
            self.counters.display_list_builds += 1;
            self.invalidate_frame();
        }
    }
}
