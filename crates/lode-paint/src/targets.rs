//! Where the hit targets are painted: [`HitMap::painted_targets`], the forward walk of the list a
//! hit test maps its point back through.
use super::*;
use transform::Homography;

/// One box, inline fragment or text fragment of [`HitMap::painted_targets`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PaintedTarget {
    /// Its element, or the text node of a text fragment.
    pub node: lode_dom::NodeId,
    /// Its bounding box in document px, `None` under a transform that flattens it.
    pub rect: Option<Rect>,
    /// The part of `rect` inside the rectangular clips around it, in document px;
    /// `None` when they cut all of it off. Clip paths and rounded corners are not applied.
    pub visible: Option<Rect>,
}

#[derive(Copy, Clone)]
struct State {
    map: Homography,
    clip: Option<Rect>,
}

fn shift(map: Homography, x: f32, y: f32) -> Homography {
    let (x, y) = (f64::from(x), f64::from(y));
    map.compose(Homography {
        m: [1.0, 0.0, x, 0.0, 1.0, y, 0.0, 0.0, 1.0],
    })
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    Rect {
        x,
        y,
        width: ((a.x + a.width).min(b.x + b.width) - x).max(0.0),
        height: ((a.y + a.height).min(b.y + b.height) - y).max(0.0),
    }
}

impl HitMap {
    /// Every hit target in paint order with the place it is painted at when the page is
    /// scrolled to `scroll`. Linear in the list; targets of the same node come in the order of
    /// its fragments.
    pub fn painted_targets(&self, scroll: Point) -> Vec<PaintedTarget> {
        let mut out = Vec::new();
        self.walk_targets(scroll, |node, rect, now, transparent| {
            if transparent {
                return false;
            }
            let rect = now.map.bounds_rect(rect);
            let visible = rect
                .map(|r| now.clip.map_or(r, |c| intersect(c, r)))
                .filter(|r| r.width > 0.0 && r.height > 0.0);
            out.push(PaintedTarget {
                node,
                rect,
                visible,
            });
            false
        });
        out
    }

    /// Where the document point `(x, y)` is from the top left corner of the first target that
    /// `of` picks, in its own coordinates and whether it is inside or not. `None` without such a
    /// target, or under a transform that cannot be undone.
    pub fn point_from(
        &self,
        (x, y): (f32, f32),
        scroll: Point,
        of: impl Fn(lode_dom::NodeId) -> bool,
    ) -> Option<Point> {
        let mut found = None;
        self.walk_targets(scroll, |node, rect, now, _| {
            if !of(node) {
                return false;
            }
            found = now
                .map
                .project_inverse(f64::from(x), f64::from(y))
                .map(|(x, y)| Point {
                    x: x as f32 - rect.x,
                    y: y as f32 - rect.y,
                })
                .filter(|p| p.x.is_finite() && p.y.is_finite());
            true
        });
        found
    }

    /// Gives `visit` every target in paint order with the state it is painted in and whether it
    /// is transparent, until it answers true.
    fn walk_targets(
        &self,
        scroll: Point,
        mut visit: impl FnMut(lode_dom::NodeId, Rect, State, bool) -> bool,
    ) {
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        let (sx, sy) = (clean(scroll.x), clean(scroll.y));
        let mut now = State {
            map: Homography::IDENTITY,
            clip: None,
        };
        // The state outside each open group and clip, and the sticky bases of `visit_hits`.
        let mut groups: Vec<State> = Vec::new();
        let mut clips: Vec<Option<Rect>> = Vec::new();
        let mut fixed: Vec<Vec<Option<Rect>>> = Vec::new();
        let mut bases: Vec<f32> = Vec::new();
        const NOTHING: Rect = Rect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
        let mut transparent = 0usize;
        for (item, owner) in self.list.items.iter().zip(&self.owners) {
            match item {
                DisplayItem::PushLayer { .. } => transparent += 1,
                DisplayItem::PopLayer => transparent = transparent.saturating_sub(1),
                DisplayItem::PushFixed => {
                    groups.push(now);
                    fixed.push(std::mem::take(&mut clips));
                    now = State {
                        map: shift(now.map, sx, sy),
                        clip: None,
                    };
                }
                DisplayItem::PopFixed => {
                    if let Some(outer) = fixed.pop() {
                        clips = outer;
                        now = groups.pop().unwrap_or(now);
                    }
                }
                DisplayItem::PushClip { rect } => {
                    clips.push(now.clip);
                    let own = now.map.bounds_rect(*rect).unwrap_or(NOTHING);
                    now.clip = Some(now.clip.map_or(own, |c| intersect(c, own)));
                }
                DisplayItem::PushClipPath { .. } => clips.push(now.clip),
                DisplayItem::PopClip | DisplayItem::PopClipPath => {
                    if let Some(outer) = clips.pop() {
                        now.clip = outer;
                    }
                }
                DisplayItem::PushTransform { matrix, .. } => {
                    groups.push(now);
                    let [a, b, c, d, e, f] = matrix.map(f64::from);
                    now.map = now.map.compose(Homography {
                        m: [a, c, e, b, d, f, 0.0, 0.0, 1.0],
                    });
                }
                DisplayItem::PushTransform3d { matrix, .. } => {
                    groups.push(now);
                    now.map = now.map.compose(Homography::from_f32(*matrix));
                }
                DisplayItem::PushSticky { shift: by } => {
                    let at = bases.last().copied().unwrap_or(sy);
                    let dy = by.at(at);
                    bases.push(at - dy);
                    groups.push(now);
                    now.map = shift(now.map, 0.0, dy);
                }
                DisplayItem::PushScroll { scroll } => {
                    let (dx, dy) = scroll_offset(scroll);
                    bases.push(dy);
                    groups.push(now);
                    now.map = shift(now.map, -dx, -dy);
                }
                DisplayItem::PopTransform | DisplayItem::PopSticky | DisplayItem::PopScroll => {
                    if let Some(outer) = groups.pop() {
                        now = outer;
                        if !matches!(item, DisplayItem::PopTransform) {
                            bases.pop();
                        }
                    }
                }
                DisplayItem::SolidRect { rect, .. } | DisplayItem::RoundedRect { rect, .. } => {
                    let Some(node) = *owner else { continue };
                    if visit(node, *rect, now, transparent != 0) {
                        return;
                    }
                }
                _ => {}
            }
        }
    }
}
