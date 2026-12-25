//! Painting a few boxes again in a display list that is already made.
//!
//! An animation changes how one box looks in every frame. While the list is built, the builder
//! notes where each stacking context starts and ends in it ([`Spot`]). When only the looks of
//! some boxes changed, [`repaint_boxes`] paints the innermost contexts around them again and puts
//! the new items where the old ones were.
//!
//! What is outside of a context depends on what it paints in few ways, and a spot keeps what is
//! needed to see that those stay the same: the counters that go through the whole page, and, for
//! a context in a group or a clip, how far it paints, since groups are as large as what is in them
//! and those with nothing in them are left out. When that changes, the context around it is
//! painted again.

use std::collections::BTreeMap;
use std::ops::Range;

use lode_dom::NodeId;
use lode_layout::{BoxPath, LayoutBox, LayoutTree, Point};

use super::*;

/// Whose box it is: a box without a node is known by its place in tree order.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Of {
    Node(NodeId),
    Order(u32),
}

impl Of {
    fn the(b: &LayoutBox) -> Of {
        b.node.map_or(Of::Order(b.order.key), Of::Node)
    }
}

/// Whether a box with the style `a` makes the same kinds of contexts and groups as one with the
/// style `b`: what is outside of a context depends on that, but not on how strong an effect is.
pub fn same_effects(a: &lode_css::ComputedStyle, b: &lode_css::ComputedStyle) -> bool {
    let effects = |s: &lode_css::ComputedStyle| {
        [
            style_makes_context(s),
            sane_opacity(s.opacity) < 1.0,
            s.has_transform(),
            s.perspective.is_some(),
            !s.filter.is_empty(),
            !s.backdrop_filter.is_empty(),
            s.clip_path.is_some(),
            !s.mask.is_empty()
                || s.mask_border.source.is_some()
                || s.mask_border.source_url.is_some(),
            s.animated_layer(),
        ]
    };
    effects(a) == effects(b)
}

/// The counters of a [`ListBuilder`] that go through all of the page.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct Counters {
    no_fixed: usize,
    fixed_blocked: usize,
    inline_outlines: usize,
    inline_stops: usize,
}

/// The innermost open group.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Group {
    None,
    /// It has no bounds: what is in it can be moved anywhere.
    Placed,
    Bounded,
}

/// The place of the item of a group or clip that is open around a part.
const NOWHERE: usize = usize::MAX;

/// What a context is in.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) struct Around {
    group: Group,
    hit_group: Group,
    pub(super) sticky: bool,
    clip: Option<Extent>,
}

/// Where a stacking context is, or what a box paints before its contents.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Spot {
    of: Of,
    /// `None` for a context.
    own: Option<Phase>,
    /// The content origin of its parent.
    frame: Point,
    /// Whether it can be painted alone.
    alone: bool,
    /// It is in a box that nobody sees through: its items were taken out, and only its hit targets
    /// are there.
    hidden: bool,
    /// It is hidden and painted no items that were taken out.
    bare: bool,
    /// The outlines that wait for the end of a context around it.
    waiting: usize,
    around: Around,
    before: Counters,
    after: Counters,
    pub(super) items: Range<usize>,
    pub(super) hits: Range<usize>,
    motion: Range<usize>,
    /// The extent of its items and of its hit targets, in a group. Until its end, that of what the
    /// group had before.
    ink: Option<Extent>,
    reach: Option<Extent>,
    /// The spots of the contexts in it come right after it, up to here. 0 until its end.
    end: usize,
}

impl Spot {
    fn paints_nothing(&self) -> bool {
        match self.hidden {
            true => self.bare,
            false => self.items.is_empty(),
        }
    }
}

/// The extent of what is in a group that is not as large as its contents: any will do.
const SOMEWHERE: Extent = Extent {
    x0: 0.0,
    y0: 0.0,
    x1: 0.0,
    y1: 0.0,
};

fn union(a: Option<Extent>, b: Option<Extent>) -> Option<Extent> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(b)),
        (a, b) => a.or(b),
    }
}

impl ListBuilder {
    fn counters(&self) -> Counters {
        Counters {
            no_fixed: self.no_fixed,
            fixed_blocked: self.fixed_blocked,
            inline_outlines: self.inline_outlines,
            inline_stops: self.inline_stops,
        }
    }

    fn around(&self) -> Around {
        // The groups around a part have no item (see `paint_spot`).
        let outside = (self.outside).map_or((Group::None, Group::None), |o| (o.group, o.hit_group));
        type Open = (usize, Option<Extent>);
        let group = |open: Option<&Open>, list: &[DisplayItem], outside| match open {
            None => Group::None,
            Some(&(NOWHERE, _)) => outside,
            Some(&(i, _)) => match list.get(i) {
                Some(
                    DisplayItem::PushFixed
                    | DisplayItem::PushSticky { .. }
                    | DisplayItem::PushScroll { .. },
                ) => Group::Placed,
                _ => Group::Bounded,
            },
        };
        Around {
            group: group(self.open.last(), &self.items, outside.0),
            hit_group: group(self.hit_open.last(), &self.hits, outside.1),
            sticky: self.in_sticky(),
            clip: self.clips.last().map(|c| c.1),
        }
    }

    /// Whether the items that `b` paints before its contents get a spot.
    pub(super) fn wants(&self, b: &LayoutBox) -> bool {
        self.record_hits && !self.wanted.is_empty() && self.wanted.contains(&Of::the(b))
    }

    /// A context (or what `b` paints of itself in the step `own`) starts here; `alone` is whether it depends on nothing that this builder does not
    /// know. Returns its spot, for [`ListBuilder::end_spot`].
    pub(super) fn begin_spot(
        &mut self,
        b: &LayoutBox,
        frame: Point,
        own: Option<Phase>,
        alone: bool,
    ) -> Option<usize> {
        if !self.record_hits {
            return None;
        }
        let around = self.around();
        let before = self.counters();
        self.spots.push(Spot {
            of: Of::the(b),
            own,
            frame,
            alone,
            hidden: false,
            bare: false,
            waiting: if own.is_none() { self.waiting } else { 0 },
            around,
            before,
            after: before,
            items: self.items.len()..self.items.len(),
            hits: self.hits.len()..self.hits.len(),
            motion: self.motion.len()..self.motion.len(),
            ink: self.open.last_mut().and_then(|g| g.1.take()),
            reach: self.hit_open.last_mut().and_then(|g| g.1.take()),
            end: 0,
        });
        let spot = self.spots.len() - 1;
        let depth = (self.open.len(), self.clips.len());
        let parent = self.spots_open.last().copied();
        self.spot_parents.push((parent, depth));
        self.spots_open.push(spot);
        Some(spot)
    }

    pub(super) fn end_spot(&mut self, spot: usize) {
        self.spots_open.pop();
        let (after, end) = (self.counters(), self.spots.len());
        let Some(s) = self.spots.get_mut(spot) else {
            return;
        };
        s.after = after;
        s.items.end = self.items.len();
        s.hits.end = self.hits.len();
        s.motion.end = self.motion.len();
        s.end = end;
        for (own, kind, open) in [
            (&mut s.ink, s.around.group, self.open.last_mut()),
            (&mut s.reach, s.around.hit_group, self.hit_open.last_mut()),
        ] {
            if let Some(group) = open {
                let before = std::mem::replace(own, group.1);
                group.1 = union(before, *own);
                if kind == Group::Placed {
                    *own = own.map(|_| SOMEWHERE);
                }
            }
        }
    }

    /// Notes that the items and layers of the spots from `first` on were taken out.
    pub(super) fn hide_spots(&mut self, first: usize) {
        let (items, motion) = (self.items.len(), self.motion.len());
        for s in self.spots.iter_mut().skip(first) {
            s.bare = s.paints_nothing();
            s.hidden = true;
            (s.items, s.motion) = (items..items, motion..motion);
        }
    }

    /// Forgets the last spots in a group or clip that was closed, as long as `gone` says so, each
    /// with all that is in it: what they painted was taken out.
    pub(super) fn drop_spots(&mut self, gone: impl Fn(&Spot) -> bool) {
        let around = self.spots_open.last().copied();
        while self.spots.len() > around.map_or(0, |a| a + 1) {
            let mut last = self.spots.len() - 1;
            while self.spot_parents[last].0 != around
                && let Some(parent) = self.spot_parents[last].0
            {
                last = parent;
            }
            // One that painted nothing before the group began is at the same place.
            let inside = self.spot_parents[last].1 > (self.open.len(), self.clips.len());
            if !inside || !gone(&self.spots[last]) {
                break;
            }
            self.spots.truncate(last);
            self.spot_parents.truncate(last);
        }
    }
}

/// Moves what comes after the end `at` of the painted context by `by`.
fn shift(place: &mut usize, at: usize, by: isize) {
    if *place >= at {
        *place = place.saturating_add_signed(by);
    }
}

/// What the builder of a list was given besides the tree (see [`build_display_list_with_layers`]).
#[derive(Copy, Clone, Debug)]
pub struct PaintInputs<'t> {
    pub doc: Option<&'t lode_dom::Document>,
    pub images: &'t BackgroundImages,
    pub frames: &'t FrameMap,
    pub sticky: &'t lode_dom::NodeMap<lode_layout::StickyShift>,
    pub scrollers: &'t lode_dom::NodeMap<ScrollLayer>,
}

/// [`build_display_list_with_layers`] after `before`: the boxes that [`repaint_boxes`] painted there
/// again are ready for that here, too.
pub fn build_display_list_again(
    tree: &LayoutTree,
    inputs: &PaintInputs<'_>,
    before: &HitMap,
) -> (DisplayList, HitMap) {
    let (list, hits) = build_lists(tree, inputs, Some(before));
    (list, hits.unwrap_or_default())
}

impl HitMap {
    /// Whether this and `other` were made of the same page. Which boxes have a spot for their own
    /// items says nothing about that, but the spots that both have are the same.
    #[doc(hidden)]
    pub fn agrees_with(&self, other: &HitMap) -> bool {
        let contexts = |map: &HitMap| {
            let mut before = vec![0];
            for s in &map.spots {
                before.push(before[before.len() - 1] + usize::from(s.own.is_none()));
            }
            let renumbered = map.spots.iter().filter(|s| s.own.is_none()).map(|s| Spot {
                end: before[s.end],
                ..s.clone()
            });
            renumbered.collect::<Vec<_>>()
        };
        let own = |s: &Spot, t: &Spot| (s.of, s.own) == (t.of, t.own) && s.own.is_some();
        let alike = |s: &Spot| {
            let mut same = other.spots.iter().filter(|t| own(s, t)).peekable();
            let end = |t: &Spot| Spot {
                end: 0,
                ..t.clone()
            };
            same.peek().is_none() || same.any(|t| end(t) == end(s))
        };
        self.list == other.list
            && self.owners == other.owners
            && self.motion == other.motion
            && self.index == other.index
            && self.adopts == other.adopts
            && contexts(self) == contexts(other)
            && self.spots.iter().all(alike)
    }
}

/// Brings `list` and `hits`, which [`build_display_list_with_layers`] made of `tree`, up to date
/// after the styles or the pictures of the boxes at `changed` changed in a way that keeps the
/// layout and the [effects](same_effects). All else must be as it was; items that were added to the end of the list stay there.
///
/// Returns `None` when that cannot be done: `list` and `hits` are then to be built again, as they
/// may be partly changed.
pub fn repaint_boxes(
    tree: &LayoutTree,
    inputs: &PaintInputs<'_>,
    changed: &[BoxPath],
    (list, hits): (&mut DisplayList, &mut HitMap),
) -> Option<()> {
    let adopted = match (&tree.root, inputs.doc) {
        (Some(root), Some(doc)) if hits.adopts => adopt::find(root, doc, inputs.scrollers),
        _ => Default::default(),
    };
    // The contexts that are painted again, by spot.
    let mut parts: BTreeMap<usize, ListPart> = BTreeMap::new();
    for path in changed {
        let way: Vec<&LayoutBox> = path.boxes(tree).collect();
        let mut done = false;
        let own = (path.own.then(|| own_spot(&hits.spots, way.last()?))).flatten();
        if path.own
            && own.is_none()
            && let Some(b) = way.last()
            && !hits.wanted.contains(&Of::the(b))
        {
            if hits.wanted.len() == MAX_WANTED {
                hits.wanted.remove(0);
            }
            hits.wanted.push(Of::the(b));
        }
        let around = spots_around(&hits.spots, &adopted, &way);
        for (i, b) in own.into_iter().chain(around) {
            let spots = &hits.spots;
            let outer = parts.range(..=i).next_back();
            done = outer.is_some_and(|(o, _)| spots[*o].end > i);
            if !done
                && let Some(part) = paint_spot(tree, inputs, &adopted, b, (&spots[i], &hits.wanted))
            {
                parts.retain(|&p, _| p < i || p >= spots[i].end);
                parts.insert(i, part);
                done = true;
            }
            if done {
                break;
            }
        }
        if !done {
            return None;
        }
    }
    // Past the limit the layers of the page depend on each other.
    let layers = hits.motion.len() + parts.values().map(|p| p.motion.len()).sum::<usize>();
    if layers >= MAX_MOTION {
        return None;
    }
    let mut targets_changed = false;
    // From the last one, so that the places of the others hold.
    for (i, part) in parts.into_iter().rev() {
        targets_changed |= replace(i, part, list, hits)?;
    }
    if targets_changed {
        hits.index = DisplayIndex::build(&hits.list);
    }
    Some(())
}

/// Most boxes with a spot for their own items.
const MAX_WANTED: usize = 64;

/// The spot of the own items of `b`, when it has one.
fn own_spot<'a>(spots: &[Spot], b: &&'a LayoutBox) -> Option<(usize, &'a LayoutBox)> {
    let of = Of::the(b);
    let mut found = (spots.iter().enumerate()).filter(|(_, s)| s.of == of && s.own.is_some());
    match (found.next(), found.next()) {
        (Some((i, s)), None) if s.alone => Some((i, b)),
        _ => None,
    }
}

/// The contexts on the `way` from the root to a changed box that can be painted alone, the
/// innermost first. Not many: more are more work than painting everything.
fn spots_around<'a>(
    spots: &[Spot],
    adopted: &adopt::Adopted<'a>,
    way: &[&'a LayoutBox],
) -> Vec<(usize, &'a LayoutBox)> {
    const MAX_TRIES: usize = 4;
    let mut out = Vec::new();
    for (at, b) in way.iter().enumerate().rev() {
        if is_stacking_context(b) || (at > 0 && is_item_context(way[at - 1], b)) {
            let of = Of::the(b);
            let mut found = spots
                .iter()
                .enumerate()
                .filter(|(_, s)| s.of == of && s.own.is_none());
            if let (Some((i, s)), None) = (found.next(), found.next())
                && s.alone
            {
                out.push((i, *b));
            }
        }
        // It is painted by another context than the ones above it in the tree.
        if out.len() == MAX_TRIES || adopted.moved.contains(&std::ptr::from_ref(*b)) {
            break;
        }
    }
    out
}

/// What a context paints, with places from its start.
struct ListPart {
    items: Vec<DisplayItem>,
    hits: Vec<DisplayItem>,
    owners: Vec<Option<NodeId>>,
    motion: Vec<Candidate>,
    spots: Vec<Spot>,
}

/// Paints the box `b` of `spot` again, with spots for the own items of `wanted`; `None` when more
/// than that would change.
fn paint_spot<'a>(
    tree: &'a LayoutTree,
    inputs: &PaintInputs<'_>,
    adopted: &adopt::Adopted<'a>,
    b: &'a LayoutBox,
    (spot, wanted): (&Spot, &[Of]),
) -> Option<ListPart> {
    let mut out = ListBuilder::new(tree, true, inputs.sticky, inputs.scrollers);
    out.wanted.extend(wanted);
    out.no_fixed = spot.before.no_fixed;
    out.fixed_blocked = spot.before.fixed_blocked;
    out.inline_outlines = spot.before.inline_outlines;
    out.inline_stops = spot.before.inline_stops;
    // What is open around it.
    let Around {
        group,
        hit_group,
        sticky: _,
        clip,
    } = spot.around;
    out.outside = Some(spot.around);
    out.clips.extend(clip.map(|c| (NOWHERE, c)));
    if group != Group::None {
        out.open.push((NOWHERE, None));
    }
    if hit_group != Group::None {
        out.hit_open.push((NOWHERE, None));
    }
    let scope = (out.open.len(), out.clips.len(), spot.waiting);
    let work = match spot.own {
        None => Work::Context(b, spot.frame, Incoming::Flat(None)),
        Some(phase) => Work::Own(b, spot.frame, phase),
    };
    let with = (tree, inputs.doc, inputs.images, inputs.frames, adopted);
    let outlines = paint_works(&mut out, vec![work], with, Some(scope));

    let open = |g: &[(usize, Option<Extent>)]| g.last().and_then(|g| g.1);
    let bare = out.items.is_empty();
    if spot.hidden {
        out.items.clear();
        out.motion.clear();
        out.hide_spots(0);
    }
    let as_before = |group, old: Option<Extent>, new: Option<Extent>| match group {
        Group::None => true,
        Group::Placed => old.is_some() == new.is_some(),
        Group::Bounded => old == new,
    };
    let targets = |hits: usize| hit_group == Group::None || (hits == 0) == spot.hits.is_empty();
    let inside = group != Group::None || clip.is_some();
    let kept = outlines == 0
        && scope == (out.open.len(), out.clips.len(), spot.waiting)
        && out.counters() == spot.after
        && as_before(group, spot.ink, open(&out.open))
        && as_before(hit_group, spot.reach, open(&out.hit_open))
        && targets(out.hits.len())
        && !(inside && bare != spot.paints_nothing())
        // Which spots an empty one is between cannot be told from its place.
        && (bare || !spot.paints_nothing())
        && (out.hits.is_empty() || !spot.hits.is_empty());
    kept.then_some(ListPart {
        items: out.items,
        hits: out.hits,
        owners: out.hit_owners,
        motion: out.motion,
        spots: out.spots,
    })
}

/// Puts `part` in the place of the context of spot `i`. Returns whether its hit targets are other
/// ones.
fn replace(i: usize, part: ListPart, list: &mut DisplayList, hits: &mut HitMap) -> Option<bool> {
    let spot = hits.spots.get(i)?.clone();
    if spot.items.end > list.items.len() {
        return None;
    }
    let ListPart {
        items: new_items,
        hits: new_hits,
        owners,
        mut motion,
        mut spots,
    } = part;
    let grown = |new: usize, old: &Range<usize>| new as isize - old.len() as isize;
    let items = grown(new_items.len(), &spot.items);
    let targets = grown(new_hits.len(), &spot.hits);
    for c in &mut motion {
        for r in [&mut c.outer, &mut c.inner] {
            *r = r.start + spot.items.start..r.end + spot.items.start;
        }
    }
    for c in &mut hits.motion[spot.motion.end..] {
        for r in [&mut c.outer, &mut c.inner] {
            shift(&mut r.start, spot.items.end, items);
            shift(&mut r.end, spot.items.end, items);
        }
    }
    let moves = grown(motion.len(), &spot.motion);
    hits.motion.splice(spot.motion.clone(), motion);

    for s in &mut spots {
        s.items = s.items.start + spot.items.start..s.items.end + spot.items.start;
        s.hits = s.hits.start + spot.hits.start..s.hits.end + spot.hits.start;
        s.motion = s.motion.start + spot.motion.start..s.motion.end + spot.motion.start;
        s.end += i;
    }
    let inner = grown(spots.len(), &(i..spot.end));
    for (at, s) in hits.spots.iter_mut().enumerate() {
        let around = at < i && s.end >= spot.end;
        if around || at >= spot.end {
            shift(&mut s.items.end, spot.items.end, items);
            shift(&mut s.hits.end, spot.hits.end, targets);
            s.motion.end = s.motion.end.saturating_add_signed(moves);
            s.end = s.end.saturating_add_signed(inner);
        }
        if at >= spot.end {
            shift(&mut s.items.start, spot.items.end, items);
            shift(&mut s.hits.start, spot.hits.end, targets);
            s.motion.start = s.motion.start.saturating_add_signed(moves);
        }
    }
    hits.spots.splice(i..spot.end, spots);

    list.items.splice(spot.items, new_items);
    let at = spot.hits;
    let same = hits.list.items[at.clone()] == new_hits[..] && hits.owners[at.clone()] == owners[..];
    if !same {
        hits.list.items.splice(at.clone(), new_hits);
        hits.owners.splice(at, owners);
    }
    Some(!same)
}
