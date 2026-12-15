//! Coalesced, interruptible animation, driven only by the view's pump clock.
use crate::View;
use lode_dom::NodeId;
use std::time::Instant;

type Point = (f32, f32);
struct Motion {
    node: Option<NodeId>,
    target: Point,
    start: Option<(Instant, Point)>,
}

#[derive(Default)]
pub(crate) struct Scrolls {
    motions: Vec<Motion>,
    pub(crate) ending: Vec<Option<NodeId>>,
}
impl Scrolls {
    pub(crate) fn request(&mut self, node: Option<NodeId>, smooth: bool, target: Point) -> bool {
        self.motions.retain(|m| m.node != node);
        if !smooth || self.motions.len() >= 32 {
            return false;
        }
        self.motions.push(Motion {
            node,
            target,
            start: None,
        });
        true
    }
    pub(crate) fn active(&self) -> bool {
        !self.motions.is_empty()
    }
    pub(crate) fn cancel(&mut self) {
        self.motions.clear()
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
                    (0., self.scroll_y),
                    (
                        0.,
                        m.target.1.clamp(
                            0.,
                            (p.layout.document_height - p.layout.viewport.height).max(0.),
                        ),
                    ),
                )
            };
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
                    p.set_offset(id, value);
                } else {
                    self.scroll_y = value.1;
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
