//! What changed between two versions of a display list: the rectangles whose pixels may
//! differ, so a compositor can keep the tiles outside them.
//!
//! The rectangles are built from the extents the rasterizer culls against vertically (see
//! [`DisplayIndex`]) and from conservative horizontal extents: an item paints nothing outside
//! them, so a pixel outside every rectangle of the changed items is painted the same in both
//! lists. A change inside a transform, filter or fixed group counts as the whole group's bounds
//! (as the index gives them), and a changed group push or pop as everything the group holds.
//! Backdrop filters read pixels around them, so any change in a list that has one damages
//! everything.
//!
//! [`DisplayIndex`]: crate::DisplayIndex

use crate::{DisplayItem, horizontal_extent, transform_groups, vertical_extent};

/// An area of a layer that may differ, in CSS px of the list's coordinate space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl DamageRect {
    /// Whether the two share an area or an edge.
    fn touches(&self, o: &DamageRect) -> bool {
        self.left <= o.right && o.left <= self.right && self.top <= o.bottom && o.top <= self.bottom
    }

    fn union(&self, o: &DamageRect) -> DamageRect {
        DamageRect {
            left: self.left.min(o.left),
            top: self.top.min(o.top),
            right: self.right.max(o.right),
            bottom: self.bottom.max(o.bottom),
        }
    }
}

/// The pixels of a layer that may differ between two lists.
#[derive(Clone, Debug, PartialEq)]
pub enum Damage {
    /// The rectangles, sorted by top edge; rectangles that touch are merged. Empty when nothing
    /// changed. Past [`MAX_RECTS`] they are widened to full rows (`left` and `right` infinite).
    Rects(Vec<DamageRect>),
    /// Anything may differ.
    All,
}

/// Most rectangles kept before they are widened to rows, and most rows before the damage
/// counts as [`Damage::All`].
const MAX_RECTS: usize = 256;

/// The damage between `old` and `new`, two versions of the same layer's items (balanced runs of
/// a display list, as a compositor layer is). Lists of the same length are compared item by
/// item; otherwise the items between the common prefix and suffix count as changed.
pub fn damage(old: &[DisplayItem], new: &[DisplayItem]) -> Damage {
    if old.len() == new.len() {
        // Same length: most likely the same structure with some items changed in place.
        let changed: Vec<usize> = (0..old.len()).filter(|&i| old[i] != new[i]).collect();
        return union(rects_at(old, &changed), rects_at(new, &changed));
    }
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let rest = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(rest)
        .take_while(|(a, b)| a == b)
        .count();
    let changed = |len: usize| (prefix..len - suffix).collect::<Vec<_>>();
    union(
        rects_at(old, &changed(old.len())),
        rects_at(new, &changed(new.len())),
    )
}

fn union(a: Damage, b: Damage) -> Damage {
    match (a, b) {
        (Damage::Rects(mut a), Damage::Rects(b)) => {
            a.extend(b);
            merged(a)
        }
        _ => Damage::All,
    }
}

/// Merges the rectangles of `rects` that touch until none do, sorted by top edge; past
/// [`MAX_RECTS`], full rows; [`Damage::All`] past that many rows.
fn merged(rects: Vec<DamageRect>) -> Damage {
    let mut out = merge_touching(rects.clone());
    if out.len() > MAX_RECTS {
        let rows = rects
            .into_iter()
            .map(|r| DamageRect {
                left: f32::NEG_INFINITY,
                right: f32::INFINITY,
                ..r
            })
            .collect();
        out = merge_touching(rows);
        if out.len() > MAX_RECTS {
            return Damage::All;
        }
    }
    Damage::Rects(out)
}

fn merge_touching(mut rects: Vec<DamageRect>) -> Vec<DamageRect> {
    // Too many to merge pairwise: leave them to the caller's row fallback.
    if rects.len() > 16 * MAX_RECTS {
        rects.sort_by(|a, b| a.top.total_cmp(&b.top));
        return rects;
    }
    loop {
        rects.sort_by(|a, b| a.top.total_cmp(&b.top));
        let mut out: Vec<DamageRect> = Vec::with_capacity(rects.len());
        let mut changed = false;
        'next: for r in rects {
            // Sorted by top: only rectangles still reaching down to `r.top` can touch it.
            for o in out.iter_mut().rev() {
                if o.touches(&r) {
                    *o = o.union(&r);
                    changed = true;
                    continue 'next;
                }
            }
            out.push(r);
        }
        if !changed {
            return out;
        }
        rects = out;
    }
}

/// The rectangles (CSS px) of what `items`, a balanced run of a display list, may paint inside
/// `area`: the extent of each item that meets it (a transform, filter or fixed group as its
/// bounds). `None` when that is not known (an unbounded item or group, a backdrop filter or
/// unbalanced groups). For a compositor that must know what paints over a layer.
pub fn paint_rects_in(items: &[DisplayItem], area: DamageRect) -> Option<Vec<DamageRect>> {
    if items
        .iter()
        .any(|i| matches!(i, DisplayItem::PushBackdropFilter { .. }))
    {
        return None;
    }
    partners(items)?;
    let groups = transform_groups(items);
    let meets = |r: &DamageRect| {
        r.left < area.right && area.left < r.right && r.top < area.bottom && area.top < r.bottom
    };
    let mut out = Vec::new();
    let mut next_group = groups.iter().peekable();
    let mut j = 0;
    while j < items.len() {
        let rect = match next_group.peek() {
            Some(g) if g.start == j => {
                j = g.end + 1;
                let r = DamageRect {
                    left: g.left,
                    top: g.top,
                    right: g.right,
                    bottom: g.bottom,
                };
                next_group.next();
                Some(r)
            }
            _ => {
                let item = &items[j];
                j += 1;
                match (vertical_extent(item), horizontal_extent(item)) {
                    (Some((top, bottom)), Some((left, right))) => Some(DamageRect {
                        left,
                        top,
                        right,
                        bottom,
                    }),
                    _ => None,
                }
            }
        };
        let Some(r) = rect else {
            continue;
        };
        if [r.left, r.top, r.right, r.bottom]
            .iter()
            .any(|v| v.is_nan())
        {
            return None;
        }
        if meets(&r) {
            out.push(r);
        }
    }
    Some(out)
}

/// A rectangle (CSS px) that holds everything `items`, a balanced run of a display list, can
/// paint, from the same extents as the damage; `None` when that is not known (an unbounded item
/// or group, or a backdrop filter). Zero-sized at the origin when nothing paints.
pub fn paint_bounds(items: &[DisplayItem]) -> Option<DamageRect> {
    let all: Vec<usize> = (0..items.len()).collect();
    match rects_at(items, &all) {
        Damage::Rects(rects) => Some(rects.iter().copied().reduce(|a, b| a.union(&b)).unwrap_or(
            DamageRect {
                left: 0.0,
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
            },
        )),
        Damage::All => None,
    }
}

/// The damage of the items at `changed` (ascending indices into `items`).
fn rects_at(items: &[DisplayItem], changed: &[usize]) -> Damage {
    if changed.is_empty() {
        return Damage::Rects(Vec::new());
    }
    if items
        .iter()
        .any(|i| matches!(i, DisplayItem::PushBackdropFilter { .. }))
    {
        return Damage::All;
    }
    let Some(partner) = partners(items) else {
        return Damage::All;
    };
    // The outermost transform, filter and fixed groups: a change inside one is its bounds.
    // They are in order and do not overlap.
    let groups = transform_groups(items);
    let group_of = |i: usize| {
        let after = groups.partition_point(|g| g.start <= i);
        after
            .checked_sub(1)
            .map(|k| &groups[k])
            .filter(|g| i <= g.end)
    };
    // A NaN bound (unknown) damages everything.
    let mut out: Vec<DamageRect> = Vec::new();
    let mut add = |r: DamageRect| {
        out.push(r);
        ![r.left, r.top, r.right, r.bottom]
            .iter()
            .any(|v| v.is_nan())
    };
    let extent = |item: &DisplayItem| {
        let (top, bottom) = vertical_extent(item)?;
        let (left, right) = horizontal_extent(item)?;
        Some(DamageRect {
            left,
            top,
            right,
            bottom,
        })
    };
    let group_rect = |g: &crate::TransformGroup| DamageRect {
        left: g.left,
        top: g.top,
        right: g.right,
        bottom: g.bottom,
    };
    // Each changed index stands for a run of items: itself, or a whole group. Runs are visited
    // once, so this is linear in the list.
    let mut last_end = None::<usize>;
    for &i in changed {
        if last_end.is_some_and(|e| i <= e) {
            continue;
        }
        if let Some(g) = group_of(i) {
            if !add(group_rect(g)) {
                return Damage::All;
            }
            last_end = Some(g.end);
            continue;
        }
        let (from, to) = match partner[i] {
            Some(p) => (i.min(p), i.max(p)),
            None => (i, i),
        };
        let mut j = from;
        while j <= to {
            let rect = match group_of(j) {
                Some(g) => {
                    j = g.end;
                    Some(group_rect(g))
                }
                None => extent(&items[j]),
            };
            if rect.is_some_and(|r| !add(r)) {
                return Damage::All;
            }
            j += 1;
        }
        last_end = Some(to);
    }
    merged(out)
}

/// For each push or pop item, the index of the item that closes or opens its group; `None`
/// for leaves. `None` overall when the groups do not nest.
fn partners(items: &[DisplayItem]) -> Option<Vec<Option<usize>>> {
    let mut out = vec![None; items.len()];
    let mut open = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match group_side(item) {
            Some(true) => open.push(i),
            Some(false) => {
                let p = open.pop()?;
                out[i] = Some(p);
                out[p] = Some(i);
            }
            None => {}
        }
    }
    open.is_empty().then_some(out)
}

/// `Some(true)` for an item that opens a group, `Some(false)` for one that closes it.
fn group_side(item: &DisplayItem) -> Option<bool> {
    use DisplayItem as D;
    match item {
        D::PushLayer { .. }
        | D::PushTransform { .. }
        | D::PushTransform3d { .. }
        | D::PushFixed
        | D::PushSticky { .. }
        | D::PushScroll { .. }
        | D::PushFilter { .. }
        | D::PushBackdropFilter { .. }
        | D::PushBlend { .. }
        | D::PushBackgroundBlend { .. }
        | D::PushClipPath { .. }
        | D::PushMask { .. }
        | D::PushClip { .. } => Some(true),
        D::PopLayer
        | D::PopTransform
        | D::PopFixed
        | D::PopSticky
        | D::PopScroll
        | D::PopFilter
        | D::PopBackdropFilter
        | D::PopBlend
        | D::PopBackgroundBlend
        | D::PopClipPath
        | D::PopMask
        | D::PopClip => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CornerRadii, Rect};
    use lode_css::Color;

    fn rect(y: f32, h: f32) -> Rect {
        Rect {
            x: 0.0,
            y,
            width: 50.0,
            height: h,
        }
    }

    fn r(left: f32, top: f32, right: f32, bottom: f32) -> DamageRect {
        DamageRect {
            left,
            top,
            right,
            bottom,
        }
    }

    fn solid(y: f32, color: Color) -> DisplayItem {
        DisplayItem::SolidRect {
            rect: rect(y, 10.0),
            color,
        }
    }

    #[test]
    fn equal_lists_have_no_damage() {
        let a = vec![solid(0.0, Color::BLACK), solid(100.0, Color::WHITE)];
        assert_eq!(damage(&a, &a.clone()), Damage::Rects(Vec::new()));
    }

    #[test]
    fn a_changed_item_damages_its_old_and_new_extent() {
        let a = vec![solid(0.0, Color::BLACK), solid(100.0, Color::BLACK)];
        let mut b = a.clone();
        b[1] = solid(300.0, Color::BLACK);
        assert_eq!(
            damage(&a, &b),
            Damage::Rects(vec![r(0.0, 100.0, 50.0, 110.0), r(0.0, 300.0, 50.0, 310.0)])
        );
        // An insertion is found between the common prefix and suffix.
        let mut c = a.clone();
        c.insert(1, solid(50.0, Color::WHITE));
        assert_eq!(
            damage(&a, &c),
            Damage::Rects(vec![r(0.0, 50.0, 50.0, 60.0)])
        );
    }

    #[test]
    fn a_changed_group_damages_what_it_holds() {
        let group = |opacity| {
            vec![
                solid(0.0, Color::BLACK),
                DisplayItem::PushLayer {
                    bounds: rect(0.0, 1000.0),
                    opacity,
                },
                solid(200.0, Color::BLACK),
                solid(400.0, Color::BLACK),
                DisplayItem::PopLayer,
            ]
        };
        assert_eq!(
            damage(&group(0.5), &group(0.6)),
            Damage::Rects(vec![r(0.0, 200.0, 50.0, 210.0), r(0.0, 400.0, 50.0, 410.0)])
        );
        // Inside a transform, the group's transformed bounds count.
        let moved = |y| {
            vec![
                DisplayItem::PushTransform {
                    bounds: rect(100.0, 100.0),
                    matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 50.0],
                },
                solid(y, Color::BLACK),
                DisplayItem::PopTransform,
            ]
        };
        assert_eq!(
            damage(&moved(100.0), &moved(120.0)),
            Damage::Rects(vec![r(0.0, 150.0, 50.0, 250.0)])
        );
    }

    #[test]
    fn a_change_damages_only_its_columns_and_touching_rects_merge() {
        let at = |x: f32, y: f32, color| DisplayItem::SolidRect {
            rect: Rect {
                x,
                y,
                width: 10.0,
                height: 10.0,
            },
            color,
        };
        let a = vec![at(0.0, 0.0, Color::BLACK), at(500.0, 0.0, Color::BLACK)];
        let mut b = a.clone();
        b[1] = at(500.0, 0.0, Color::WHITE);
        assert_eq!(
            damage(&a, &b),
            Damage::Rects(vec![r(500.0, 0.0, 510.0, 10.0)])
        );
        // Two changes that overlap become one rectangle around both.
        b[0] = at(505.0, 5.0, Color::WHITE);
        assert_eq!(
            damage(&a, &b),
            Damage::Rects(vec![r(0.0, 0.0, 10.0, 10.0), r(500.0, 0.0, 515.0, 15.0)])
        );
        // Past the cap they widen to rows.
        let many = |color| {
            (0..300)
                .map(|i| at(i as f32 * 20.0, (i / 2) as f32 * 20.0, color))
                .collect::<Vec<_>>()
        };
        match damage(&many(Color::BLACK), &many(Color::WHITE)) {
            Damage::Rects(rs) => {
                assert_eq!(rs.len(), 150);
                assert!(
                    rs.iter()
                        .all(|r| r.left == f32::NEG_INFINITY && r.right == f32::INFINITY)
                );
            }
            Damage::All => panic!("150 rows fit"),
        }
    }

    #[test]
    fn a_backdrop_filter_or_broken_nesting_damages_everything() {
        let backdrop = |y| {
            vec![
                DisplayItem::PushBackdropFilter {
                    bounds: rect(0.0, 10.0),
                    rect: rect(0.0, 10.0),
                    radii: CornerRadii::default(),
                    filters: Vec::new(),
                    opacity: 1.0,
                },
                DisplayItem::PopBackdropFilter,
                solid(y, Color::BLACK),
            ]
        };
        assert_eq!(damage(&backdrop(100.0), &backdrop(200.0)), Damage::All);
        let a = vec![DisplayItem::PopClip, solid(0.0, Color::BLACK)];
        let b = vec![DisplayItem::PopClip, solid(5.0, Color::BLACK)];
        assert_eq!(damage(&a, &b), Damage::All);
    }
    #[test]
    fn paint_rects_in_lists_what_meets_an_area() {
        use lode_css::Color;
        let rect = |x: f32, y: f32| DisplayItem::SolidRect {
            rect: crate::Rect {
                x,
                y,
                width: 10.0,
                height: 10.0,
            },
            color: Color::BLACK,
        };
        let area = DamageRect {
            left: 0.0,
            top: 0.0,
            right: 50.0,
            bottom: 50.0,
        };
        let items = vec![rect(5.0, 5.0), rect(100.0, 5.0), rect(45.0, 45.0)];
        let rects = paint_rects_in(&items, area).expect("known extents");
        assert_eq!(rects.len(), 2);
        assert!(rects.iter().all(|r| r.left < 50.0 && r.top < 50.0));
        // Unbalanced groups: not known.
        let open = vec![DisplayItem::PopClip, rect(5.0, 5.0)];
        assert_eq!(paint_rects_in(&open, area), None);
    }
}
