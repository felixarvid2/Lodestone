//! Scroll containers (CSS Overflow 3): per-box scroll offsets, wheel and key scrolling with
//! scroll chaining, and scrolling a rectangle into view.
//!
//! A box with `overflow-x` or `overflow-y` of `hidden`, `scroll` or `auto` is a scroll
//! container ([`lode_layout::scroll_containers`]). Its offset lives in the page, keyed by the
//! generating element's [`lode_dom::NodeId`], is clamped to `0..=max` of the scrollable overflow
//! area (content extent minus the padding box) after every layout, survives restyles and
//! relayouts (a resize, a DOM edit) and is dropped with the page on navigation. The display list
//! and hit map are built from [`lode_layout::apply_scroll`], so what is painted is what is hit;
//! the boxes of [`Page::scroll_layers`] are left unscrolled there and painted in scroll groups
//! that the rasterizer and the hit map move (a compositor scrolls them by itself).
//!
//! - **Wheel** ([`crate::InputEvent::WheelAt`]): per axis, the innermost user-scrollable
//!   container (`overflow` of `auto` or `scroll`) among the ancestors-or-self of the element
//!   under the pointer that can still move in the direction of the delta takes the whole delta
//!   (clamped); if none can, the page scrolls. A box at its end with
//!   `overscroll-behavior` `contain` or `none` keeps the delta instead of chaining to its
//!   ancestors or the page (CSS Overscroll 1 §3; no bounce or glow exists, so the two behave
//!   alike). `overflow: hidden` boxes are never scrolled by the user. Inside an `<iframe>` the
//!   same applies to the frame's document first
//!   (its own containers, then its own vertical scroll), and what nobody there takes comes back
//!   here (see the `frames` module). The DOM ancestor chain stands in for the containing-block chain, so
//!   an absolutely positioned box that escapes its DOM parent's clip still chains through that
//!   parent.
//! - **Keys**: ArrowUp/Down, PageUp/Down and Space scroll the innermost user-scrollable
//!   container that contains the focused element (page size = 90% of its height) and chain like
//!   the wheel (including `overscroll-behavior` at a container's end); Home and End jump that
//!   container (no chaining). Without focus, or without such a container, the page scrolls.
//! - **Into view**: Tab focus scrolls the element into view with the least movement through all
//!   its scroll-container ancestors (hidden ones too, as `scrollIntoView` does) and then the
//!   page; a fragment navigation aligns the target to the top edge of each. The target's
//!   scroll snap area (its border box grown by `scroll-margin`) is aligned instead of the bare
//!   border box, and the window a container or the viewport offers is its padding box inset by
//!   `scroll-padding` (the root element's for the viewport).
//! - **Snapping** (CSS Scroll Snap 1 §2, §6): after wheel, scroll-key, Tab-focus and fragment
//!   scrolling, a scroll container whose `scroll-snap-type` is not `none` (and the viewport,
//!   from the root element's) settles on the nearest snap position; a wheel step or a scroll
//!   key takes the nearest one past where it started in its direction, when there is one (so
//!   a short step still reaches the next position). Its snap targets are the
//!   descendants whose nearest scroll container ancestor it is, at most
//!   [`MAX_SNAP_TARGETS`] per document in tree order; each target's border box grown by
//!   `scroll-margin` is aligned by `scroll-snap-align` (`start` / `end` follow `direction`
//!   on the horizontal axis) in the `scroll-padding`-inset snapport, and positions are
//!   clamped to the scroll range. `mandatory` always snaps; `proximity` snaps within
//!   [`SNAP_PROXIMITY_FRACTION`] (half) of the snapport on that axis; `scroll-snap-stop:
//!   always` stops at the first such position crossed in the direction of the scroll, while
//!   fragment navigation and scroll-into-view take the nearest position. Limits: programmatic
//!   scrolling (`set_scroll_offset_of`, CSSOM `scrollTo`), scrollbar dragging, smooth scroll
//!   animation targets and find's page scroll do not snap; viewport wheel snapping operates on both axes.
//! - Scrollbars are overlays and opt-in, see the `scrollbar` module; `scrollbar-gutter: stable`
//!   reserves the gutter in layout (see `lode_layout::scroll`) whether or not a bar is shown.
//!   Scrolled content is translated inside the container's existing clip; boxes are not followed
//!   through transforms.
//! - [`View::scroll_offset_of`] reads an offset and [`View::set_scroll_offset_of`] sets one
//!   programmatically (also for `overflow: hidden`), clamped.

use std::collections::{HashMap, HashSet};

use lode_css::{
    Direction, Edges, LengthPercentageAuto, OverscrollBehavior, ScrollSnapAlign, ScrollSnapStop,
    ScrollSnapStrictness, ScrollSnapType, SnapAlign, StyledDocument,
};
use lode_dom::{Document, NodeId, NodeMap, NodeSet};
use lode_layout::{LayoutBox, LayoutTree, Point, Rect, ScrollContainer};

use crate::{NodeHandle, Page, View};

/// Most snap targets considered per document, in tree order; further elements with
/// `scroll-snap-align` are ignored (see `docs/SECURITY_MODEL.md`).
pub(crate) const MAX_SNAP_TARGETS: usize = 4096;

/// `proximity` snaps when the nearest snap position is within this fraction of the
/// snapport's size on that axis (the UA-defined threshold of CSS Scroll Snap 1 §6.1).
pub(crate) const SNAP_PROXIMITY_FRACTION: f32 = 0.5;

/// What [`Page::refresh_scroll`] did: the viewport offset after re-snapping, and whether a
/// re-snap changed an offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RefreshScroll {
    pub(crate) scroll_y: f32,
    pub(crate) moved: bool,
}

/// The snap positions of each snap container of a document.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SnapData {
    /// Keyed by the container's element; `None` is the viewport (the root element's
    /// `scroll-snap-type`). Only containers whose `scroll-snap-type` is not `none` are present.
    groups: HashMap<Option<NodeId>, SnapGroup>,
    /// Each snap target's snap position per axis and the scroll snap container it belongs to.
    targets: HashMap<NodeId, TargetSnap>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SnapPosition {
    offset: f32,
    stop: ScrollSnapStop,
    target: NodeId,
}

#[derive(Clone, Debug, PartialEq)]
struct TargetSnap {
    owner: Option<NodeId>,
    x: Option<f32>,
    y: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
struct SnapGroup {
    strict_x: Option<ScrollSnapStrictness>,
    strict_y: Option<ScrollSnapStrictness>,
    /// Snap positions per axis, clamped to the scroll range, sorted by offset and preferring
    /// the focused element, then the targeted one, among targets at the same position.
    x: Vec<SnapPosition>,
    y: Vec<SnapPosition>,
    /// The snapport: the port inset by `scroll-padding` (for the viewport, the viewport).
    region: Rect,
    max_x: f32,
    max_y: f32,
    /// The container's `direction`: `start` / `end` swap on the horizontal axis.
    rtl: bool,
    /// The scroll snap container's writing mode is vertical (its block axis is horizontal).
    vertical: bool,
}

fn finite_nonneg(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

fn clamp_offset(v: f32, max: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, finite_nonneg(max))
    }
}

fn inset_region(p: &Edges<LengthPercentageAuto>, w: f32, h: f32) -> Rect {
    let (l, r) = (
        padding_px(p.left.clone(), w),
        padding_px(p.right.clone(), w),
    );
    let (t, b) = (
        padding_px(p.top.clone(), h),
        padding_px(p.bottom.clone(), h),
    );
    Rect {
        x: l,
        y: t,
        width: finite_nonneg(w - l - r),
        height: finite_nonneg(h - t - b),
    }
}

fn add_box(out: &mut NodeMap<Rect>, node: NodeId, r: Rect) {
    if !(r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite()) {
        return;
    }
    if !(r.width > 0.0 && r.height > 0.0) {
        return;
    }
    out.entry(node)
        .and_modify(|a| {
            let (x0, y0) = (a.x.min(r.x), a.y.min(r.y));
            let (x1, y1) = (
                (a.x + a.width).max(r.x + r.width),
                (a.y + a.height).max(r.y + r.height),
            );
            *a = Rect {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: y1 - y0,
            };
        })
        .or_insert(r);
}

/// The border boxes of the elements in `wanted` (their own boxes and inline fragments,
/// not their descendants'), in document px.
fn target_boxes(root: &LayoutBox, wanted: &NodeSet) -> NodeMap<Rect> {
    let mut out = NodeMap::default();
    let mut stack: Vec<(&LayoutBox, Point)> = vec![(root, Point::default())];
    while let Some((b, frame)) = stack.pop() {
        let own = lode_layout::content_origin(b, frame);
        if let Some(n) = b.node
            && wanted.contains(&n)
        {
            add_box(&mut out, n, lode_layout::placed(b, frame).border_box());
        }
        for line in &b.lines {
            for ib in &line.inline_boxes {
                if wanted.contains(&ib.node) {
                    add_box(
                        &mut out,
                        ib.node,
                        Rect {
                            x: own.x + ib.rect.x,
                            y: own.y + ib.rect.y,
                            width: ib.rect.width,
                            height: ib.rect.height,
                        },
                    );
                }
            }
            stack.extend(line.atomics.iter().map(|a| (&a.layout, own)));
        }
        stack.extend(b.children.iter().map(|c| (c, own)));
    }
    out
}

/// The offset that aligns `align` of `area` on one axis of `region`.
fn align_position(align: SnapAlign, area: Rect, region: Rect, horizontal: bool, rtl: bool) -> f32 {
    let (start, len, p_start, p_len) = if horizontal {
        (area.x, area.width, region.x, region.width)
    } else {
        (area.y, area.height, region.y, region.height)
    };
    let align = match (align, horizontal, rtl) {
        (SnapAlign::Start, true, true) => SnapAlign::End,
        (SnapAlign::End, true, true) => SnapAlign::Start,
        (a, _, _) => a,
    };
    match align {
        SnapAlign::None => 0.0,
        SnapAlign::Start => start - p_start,
        SnapAlign::End => (start + len) - (p_start + p_len),
        SnapAlign::Center => (start + len * 0.5) - (p_start + p_len * 0.5),
    }
}

/// Brings the areas of `scrollers` up to date, and `offsets` with them, where all that changed in
/// `layout` is how the boxes at `boxes` are painted: a transform there moves what a container
/// scrolls to. Returns false when more than that depends on it, as with `more`.
pub(crate) fn refresh_moved(
    layout: &LayoutTree,
    boxes: &[lode_layout::BoxPath],
    scrollers: &mut NodeMap<ScrollContainer>,
    offsets: &mut NodeMap<(f32, f32)>,
    (snaps, author, more): (&SnapData, &[lode_css::Stylesheet], bool),
) -> bool {
    let transformed = |path: &&lode_layout::BoxPath| {
        let last = path.boxes(layout).last();
        last.is_some_and(|b| b.style.has_transform())
    };
    let moved: Vec<_> = boxes.iter().filter(transformed).collect();
    if scrollers.is_empty() || moved.is_empty() {
        return true;
    }
    if more || !snaps.groups.is_empty() || author.iter().any(|s| s.has_scroll_state_queries()) {
        return false;
    }
    for c in lode_layout::scroll_containers_around(layout, &moved) {
        if let Some(off) = offsets.get_mut(&c.node) {
            *off = c.clamp(*off);
            if *off == (0.0, 0.0) {
                offsets.remove(&c.node);
            }
        }
        scrollers.insert(c.node, c);
    }
    if cfg!(debug_assertions) {
        let all = lode_layout::scroll_containers(layout).into_iter();
        let all: NodeMap<_> = all.map(|c| (c.node, c)).collect();
        assert!(all == *scrollers, "a container scrolls elsewhere");
    }
    true
}

/// Snap positions of every snap container (and of the viewport) from the unscrolled
/// `layout` and the computed `styles`. `viewport` is the viewport's CSS size; `viewport_x`
/// says whether the viewport scrolls horizontally (both pages and frames can).
pub(crate) fn build_snaps(
    styles: &StyledDocument,
    document: &Document,
    layout: &LayoutTree,
    scrollers: &NodeMap<ScrollContainer>,
    viewport: (f32, f32),
    viewport_x: bool,
    targeted: Option<NodeId>,
) -> SnapData {
    let mut groups: HashMap<Option<NodeId>, SnapGroup> = HashMap::new();
    let root = document.document_element();
    if let Some(s) = root.and_then(|n| styles.get(n)) {
        let t = s.scroll_snap_type;
        if t != ScrollSnapType::None {
            let (w, h) = (finite_nonneg(viewport.0), finite_nonneg(viewport.1));
            let sx = if viewport_x { t.horizontal() } else { None };
            let sy = t.vertical();
            if sx.is_some() || sy.is_some() {
                groups.insert(
                    None,
                    SnapGroup {
                        strict_x: sx,
                        strict_y: sy,
                        x: Vec::new(),
                        y: Vec::new(),
                        region: inset_region(&s.scroll_padding, w, h),
                        max_x: lode_layout::scroll_range(layout.document_width, w),
                        max_y: lode_layout::scroll_range(layout.document_height, h),
                        rtl: s.direction == Direction::Rtl,
                        vertical: s.writing_mode.is_vertical(),
                    },
                );
            }
        }
    }
    for (&node, c) in scrollers {
        let Some(s) = styles.get(node) else {
            continue;
        };
        let t = s.scroll_snap_type;
        if t == ScrollSnapType::None {
            continue;
        }
        let sx = if c.scrolls_x { t.horizontal() } else { None };
        let sy = if c.scrolls_y { t.vertical() } else { None };
        if sx.is_none() && sy.is_none() {
            continue;
        }
        groups.insert(
            Some(node),
            SnapGroup {
                strict_x: sx,
                strict_y: sy,
                x: Vec::new(),
                y: Vec::new(),
                region: viewing_region(styles, c),
                max_x: finite_nonneg(c.max_x()),
                max_y: finite_nonneg(c.max_y()),
                rtl: s.direction == Direction::Rtl,
                vertical: s.writing_mode.is_vertical(),
            },
        );
    }
    if groups.is_empty() {
        return SnapData {
            groups,
            targets: HashMap::new(),
        };
    }

    struct Info {
        node: NodeId,
        align: ScrollSnapAlign,
        stop: ScrollSnapStop,
        owner: Option<NodeId>,
    }
    // Tree order (depth-first, children in order), with the nearest strict scroll
    // container ancestor of each node.
    let mut targets: Vec<Info> = Vec::new();
    let mut stack: Vec<(NodeId, Option<NodeId>)> = vec![(document.root(), None)];
    while let Some((n, owner)) = stack.pop() {
        let next = if scrollers.contains_key(&n) {
            Some(n)
        } else {
            owner
        };
        if let Some(s) = styles.get(n) {
            let align = s.scroll_snap_align;
            if (align.block != SnapAlign::None || align.inline != SnapAlign::None)
                && targets.len() < MAX_SNAP_TARGETS
            {
                targets.push(Info {
                    node: n,
                    align,
                    stop: s.scroll_snap_stop,
                    owner,
                });
            }
        }
        let kids: Vec<NodeId> = document.flat_children(n).collect();
        stack.extend(kids.into_iter().rev().map(|c| (c, next)));
    }
    if targets.is_empty() {
        return SnapData {
            groups,
            targets: HashMap::new(),
        };
    }
    let wanted: NodeSet = targets.iter().map(|t| t.node).collect();
    let mut boxes = match &layout.root {
        Some(root_box) => target_boxes(root_box, &wanted),
        None => Default::default(),
    };
    // An inline element without a box or painted fragment falls back to the union of
    // its content (see `keyboard::element_rects`).
    let missing: NodeSet = wanted
        .iter()
        .copied()
        .filter(|n| !boxes.contains_key(n))
        .collect();
    if !missing.is_empty()
        && let Some(root_box) = &layout.root
    {
        boxes.extend(crate::keyboard::element_rects(document, &missing, root_box));
    }
    let mut target_map: HashMap<NodeId, TargetSnap> = HashMap::new();
    for t in targets {
        let Some(&rect) = boxes.get(&t.node) else {
            continue;
        };
        let Some(g) = groups.get_mut(&t.owner) else {
            continue;
        };
        let area = snap_area(styles, t.node, rect);
        let entry = target_map.entry(t.node).or_insert(TargetSnap {
            owner: t.owner,
            x: None,
            y: None,
        });
        if g.strict_y.is_some() && t.align.block != SnapAlign::None {
            let pos = align_position(t.align.block, area, g.region, false, false);
            let pos = clamp_offset(pos, g.max_y);
            g.y.push(SnapPosition {
                offset: pos,
                stop: t.stop,
                target: t.node,
            });
            entry.y = Some(pos);
        }
        if g.strict_x.is_some() && t.align.inline != SnapAlign::None {
            let pos = align_position(t.align.inline, area, g.region, true, g.rtl);
            let pos = clamp_offset(pos, g.max_x);
            g.x.push(SnapPosition {
                offset: pos,
                stop: t.stop,
                target: t.node,
            });
            entry.x = Some(pos);
        }
    }
    // At one snap position, prefer the focused element, then the targeted one (CSS Scroll
    // Snap 1 §5.4); otherwise keep tree order.
    let focus = document.focus();
    let rank = |target: NodeId| -> u8 {
        if Some(target) == focus {
            0
        } else if Some(target) == targeted {
            1
        } else {
            2
        }
    };
    for g in groups.values_mut() {
        for list in [&mut g.x, &mut g.y] {
            list.sort_by(|a, b| {
                a.offset
                    .total_cmp(&b.offset)
                    .then_with(|| rank(a.target).cmp(&rank(b.target)))
            });
        }
    }
    SnapData {
        groups,
        targets: target_map,
    }
}

fn snap_axis(
    strict: Option<ScrollSnapStrictness>,
    positions: &[SnapPosition],
    before: f32,
    after: f32,
    port: f32,
    directional: bool,
) -> f32 {
    let Some(strict) = strict else {
        return after;
    };
    if positions.is_empty() {
        return after;
    }
    if directional {
        if before == after {
            return after;
        }
        let delta = after - before;
        let mut stop_at: Option<f32> = None;
        for pos in positions {
            let p = pos.offset;
            if pos.stop != ScrollSnapStop::Always {
                continue;
            }
            let crossed = if delta > 0.0 {
                p > before && p <= after
            } else {
                p < before && p >= after
            };
            if !crossed {
                continue;
            }
            match stop_at {
                None => stop_at = Some(p),
                Some(b) => {
                    let closer = if delta > 0.0 { p < b } else { p > b };
                    if closer {
                        stop_at = Some(p);
                    }
                }
            }
        }
        if let Some(p) = stop_at {
            return p;
        }
    }
    // A directional scroll (a wheel step, a scroll key) picks among the positions past
    // `before` in its direction when there are any, so a step shorter than half the gap
    // to the next position still gets there instead of snapping back.
    let ahead = |p: f32| {
        !directional
            || before == after
            || if after > before {
                p > before
            } else {
                p < before
            }
    };
    let any_ahead = positions.iter().any(|pos| ahead(pos.offset));
    let mut best = after;
    let mut best_d = f32::INFINITY;
    let mut found = false;
    for pos in positions {
        let p = pos.offset;
        if any_ahead && !ahead(p) {
            continue;
        }
        let d = (p - after).abs();
        if !found || d < best_d || (d == best_d && p < best) {
            best = p;
            best_d = d;
            found = true;
        }
    }
    if !found {
        return after;
    }
    if strict == ScrollSnapStrictness::Proximity
        && best_d > finite_nonneg(port) * SNAP_PROXIMITY_FRACTION
    {
        return after;
    }
    best
}

/// Whether two snap offsets name the same position (the tolerance `snapped_states` uses).
fn same_offset(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3
}

/// The position nearest to `after` among `positions`, preferring the first one at a tie.
fn nearest_position(positions: &[SnapPosition], after: f32) -> Option<f32> {
    let mut best = after;
    let mut best_d = f32::INFINITY;
    let mut found = false;
    for pos in positions {
        let p = pos.offset;
        let d = (p - after).abs();
        if !found || d < best_d || (d == best_d && p < best) {
            best = p;
            best_d = d;
            found = true;
        }
    }
    found.then_some(best)
}

/// The new offset for one axis after a layout or style change when the container was snapped
/// to the target at `old_offset`: stay on that target when it still aligns on this axis, and
/// otherwise snap to the nearest position (CSS Scroll Snap 1 §5.4).
fn resnap_axis(
    older: &[SnapPosition],
    newer: &[SnapPosition],
    old_offset: f32,
    current: f32,
    focus: Option<NodeId>,
    targeted: Option<NodeId>,
) -> Option<f32> {
    // Among the boxes aligned at the old offset, prefer the focused element, then the targeted
    // one (CSS Scroll Snap 1 §5.4).
    let mut fallback = None;
    let mut chosen = None;
    for p in older.iter().filter(|p| same_offset(p.offset, old_offset)) {
        if Some(p.target) == focus {
            chosen = Some(p.target);
            break;
        }
        if Some(p.target) == targeted && chosen.is_none() {
            chosen = Some(p.target);
        }
        if fallback.is_none() {
            fallback = Some(p.target);
        }
    }
    let target = chosen.or(fallback)?;
    if let Some(pos) = newer.iter().find(|p| p.target == target) {
        return Some(pos.offset);
    }
    nearest_position(newer, current)
}

impl SnapData {
    /// Re-snaps after a layout or style change. `old` holds the positions before the change
    /// and `old_offsets` / `old_viewport` the offsets they were at; `self` holds the new
    /// positions and the current offsets are in `offsets` / `viewport`. A container that was
    /// snapped to a target stays on it when the target still exists and aligns on that axis;
    /// otherwise it snaps to the nearest position. The change is immediate (CSS Scroll Snap 1
    /// §5.4). Returns the containers whose offset changed (the viewport is `None`).
    pub(crate) fn resnap(
        old: &SnapData,
        new: &SnapData,
        (old_offsets, old_viewport): (&NodeMap<(f32, f32)>, (f32, f32)),
        offsets: &mut NodeMap<(f32, f32)>,
        viewport: &mut (f32, f32),
        scrollers: &NodeMap<ScrollContainer>,
        (focus, targeted): (Option<NodeId>, Option<NodeId>),
    ) -> Vec<Option<NodeId>> {
        let mut moved = Vec::new();
        for (&key, old_group) in &old.groups {
            let Some(new_group) = new.groups.get(&key) else {
                continue;
            };
            let old_off = match key {
                Some(n) => old_offsets.get(&n).copied().unwrap_or((0.0, 0.0)),
                None => old_viewport,
            };
            let cur = match key {
                Some(n) => offsets.get(&n).copied().unwrap_or((0.0, 0.0)),
                None => *viewport,
            };
            let mut to = cur;
            if new_group.strict_x.is_some()
                && let Some(x) = resnap_axis(
                    &old_group.x,
                    &new_group.x,
                    old_off.0,
                    cur.0,
                    focus,
                    targeted,
                )
            {
                to.0 = x;
            }
            if new_group.strict_y.is_some()
                && let Some(y) = resnap_axis(
                    &old_group.y,
                    &new_group.y,
                    old_off.1,
                    cur.1,
                    focus,
                    targeted,
                )
            {
                to.1 = y;
            }
            to = match key {
                Some(n) => match scrollers.get(&n) {
                    Some(c) => c.clamp(to),
                    None => continue,
                },
                None => (
                    clamp_offset(to.0, new_group.max_x),
                    clamp_offset(to.1, new_group.max_y),
                ),
            };
            if to != cur {
                moved.push(key);
                match key {
                    Some(n) => {
                        if to == (0.0, 0.0) {
                            offsets.remove(&n);
                        } else {
                            offsets.insert(n, to);
                        }
                    }
                    None => *viewport = to,
                }
            }
        }
        moved
    }

    /// Whether the viewport (the root element's `scroll-snap-type`) snaps.
    pub(crate) fn snaps_viewport(&self) -> bool {
        self.groups.contains_key(&None)
    }

    /// The elements that own a snap container (not the viewport).
    pub(crate) fn container_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.groups.keys().filter_map(|k| *k)
    }

    /// The snap axes each target is snapped on (CSS Conditional Rules 5 §6.3.3): physical X/Y
    /// and the block/inline axes of its scroll snap container. `viewport` is the viewport's
    /// offset `(scroll_x, scroll_y)`. Bounded by the targets recorded when the snap positions
    /// were built.
    pub(crate) fn snapped_states(
        &self,
        viewport: (f32, f32),
        offsets: &NodeMap<(f32, f32)>,
    ) -> HashMap<NodeId, u8> {
        use lode_css::ScrollState;
        let mut out: HashMap<NodeId, u8> = HashMap::new();
        if self.targets.is_empty() {
            return out;
        }
        // A target is snapped on an axis when the container's current offset is its snap
        // position there (the settled state the scroll snap positions define).
        let mut current: HashMap<Option<NodeId>, ((f32, f32), bool)> = HashMap::new();
        for (&owner, g) in &self.groups {
            let cur = match owner {
                Some(n) => offsets.get(&n).copied().unwrap_or((0.0, 0.0)),
                None => viewport,
            };
            current.insert(owner, (cur, g.vertical));
        }
        for (&node, t) in &self.targets {
            let Some(&(cur, vertical)) = current.get(&t.owner) else {
                continue;
            };
            let x = t.x.is_some_and(|p| (p - cur.0).abs() <= 1e-3);
            let y = t.y.is_some_and(|p| (p - cur.1).abs() <= 1e-3);
            if !x && !y {
                continue;
            }
            let mut bits = 0u8;
            if x {
                bits |= ScrollState::SNAPPED_X;
            }
            if y {
                bits |= ScrollState::SNAPPED_Y;
            }
            let (block, inline) = if vertical { (x, y) } else { (y, x) };
            if block {
                bits |= ScrollState::SNAPPED_BLOCK;
            }
            if inline {
                bits |= ScrollState::SNAPPED_INLINE;
            }
            *out.entry(node).or_insert(0) |= bits;
        }
        out
    }

    /// The offset of `key`'s container (or of the viewport for `None`) after snapping from
    /// `before` to `after`. `directional` stops at a `scroll-snap-stop: always` position
    /// crossed in the direction of `before` -> `after`; without it only the nearest position
    /// is chosen (scroll-into-view, fragment navigation).
    pub(crate) fn snap(
        &self,
        key: Option<NodeId>,
        before: (f32, f32),
        after: (f32, f32),
        directional: bool,
    ) -> (f32, f32) {
        let Some(g) = self.groups.get(&key) else {
            return after;
        };
        (
            snap_axis(
                g.strict_x,
                &g.x,
                before.0,
                after.0,
                g.region.width,
                directional,
            ),
            snap_axis(
                g.strict_y,
                &g.y,
                before.1,
                after.1,
                g.region.height,
                directional,
            ),
        )
    }

    pub(crate) fn snap_nearest(&self, key: Option<NodeId>, after: (f32, f32)) -> (f32, f32) {
        self.snap(key, after, after, false)
    }
}

/// Snaps the scroll offsets (in `offsets`) of the snap containers whose offset changed
/// since `before`; returns whether an offset changed. `scrollers` clamps the result.
pub(crate) fn snap_offsets(
    snaps: &SnapData,
    scrollers: &NodeMap<ScrollContainer>,
    offsets: &mut NodeMap<(f32, f32)>,
    before: &NodeMap<(f32, f32)>,
    directional: bool,
) -> bool {
    let mut updates: Vec<(NodeId, (f32, f32))> = Vec::new();
    for n in snaps.container_nodes() {
        let Some(c) = scrollers.get(&n) else {
            continue;
        };
        let old = before.get(&n).copied().unwrap_or((0.0, 0.0));
        let now = offsets.get(&n).copied().unwrap_or((0.0, 0.0));
        if old == now {
            continue;
        }
        let snapped = c.clamp(snaps.snap(Some(n), old, now, directional));
        if snapped != now {
            updates.push((n, snapped));
        }
    }
    let mut changed = false;
    for (n, to) in updates {
        if to == (0.0, 0.0) {
            offsets.remove(&n);
        } else {
            offsets.insert(n, to);
        }
        changed = true;
    }
    changed
}

/// The px of one `scroll-padding` side against `base`; never negative or NaN.
pub(crate) fn padding_px(v: LengthPercentageAuto, base: f32) -> f32 {
    let px = match v {
        LengthPercentageAuto::Px(px) => px,
        LengthPercentageAuto::Percent(p) => p / 100.0 * base,
        LengthPercentageAuto::Calc(c) => c.resolve(base),
        // `scroll-padding` takes a length-percentage; `anchor()` and `anchor-size()`
        // cannot occur in it.
        LengthPercentageAuto::Auto
        | LengthPercentageAuto::Anchor(_)
        | LengthPercentageAuto::AnchorSize(_) => 0.0,
    };
    if px.is_nan() { 0.0 } else { px.max(0.0) }
}

/// The scroll snap area of `node`: `rect` (a box of it, in unscrolled layout coordinates)
/// grown by its `scroll-margin`. A negative margin shrinks the area, never below no area.
pub(crate) fn snap_area(styles: &StyledDocument, node: NodeId, rect: Rect) -> Rect {
    let m = styles
        .get(node)
        .map_or(Edges::all(0.0), |s| s.scroll_margin);
    let (l, r) = (m.left, m.right);
    let (t, b) = (m.top, m.bottom);
    Rect {
        x: rect.x - l,
        y: rect.y - t,
        width: (rect.width + l + r).max(0.0),
        height: (rect.height + t + b).max(0.0),
    }
}

/// The optimal viewing region of `c`: its padding box inset by its `scroll-padding`
/// (percentages of the scrollport's width and height).
pub(crate) fn viewing_region(styles: &StyledDocument, c: &ScrollContainer) -> Rect {
    let p = styles
        .get(c.node)
        .map_or(Edges::all(LengthPercentageAuto::Auto), |s| {
            s.scroll_padding.clone()
        });
    let (l, r) = (
        padding_px(p.left, c.port.width),
        padding_px(p.right, c.port.width),
    );
    let (t, b) = (
        padding_px(p.top, c.port.height),
        padding_px(p.bottom, c.port.height),
    );
    Rect {
        x: c.port.x + l,
        y: c.port.y + t,
        width: (c.port.width - l - r).max(0.0),
        height: (c.port.height - t - b).max(0.0),
    }
}

/// Most scroll containers a [`crate::PaintSnapshot`] lists as wheel regions; a page with more
/// scrolls through the view.
pub const MAX_WHEEL_REGIONS: usize = 256;

/// The most nodes [`Page::may_be_hit`] looks at in one scroll container.
const MAX_HIT_WALK: usize = 4096;

fn intersect_rect(a: lode_layout::Rect, b: lode_layout::Rect) -> lode_layout::Rect {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = (
        (a.x + a.width).min(b.x + b.width),
        (a.y + a.height).min(b.y + b.height),
    );
    lode_layout::Rect {
        x: x0,
        y: y0,
        width: (x1 - x0).max(0.0),
        height: (y1 - y0).max(0.0),
    }
}

impl Page {
    /// Whether a compositor may scroll the page by itself for a wheel outside
    /// [`wheel_regions`](Self::wheel_regions): no script listener that may cancel `wheel`
    /// anywhere on the page or that the regions do not know (passive ones see the wheel afterwards, through [`crate::View::wheel_scrolled_at`]), no
    /// box the user can scroll or `<iframe>` (whose document takes the wheel first) that the
    /// regions cannot follow, no viewport snapping and nothing painted for the current offset.
    pub(crate) fn compositor_scrollable(&self) -> bool {
        self.user_scrolls().1
            && self.wheel_listeners_placed()
            && !self.paint_follows_scroll()
            && (self.bar_items == 0 || !self.viewport_bar_moves())
            && !self.snaps.snaps_viewport()
            && self.wheel_regions().is_some()
    }

    /// Whether the scroll keys may scroll the page on a compositor that may scroll it for
    /// wheels: they scroll only the page, because nothing has focus or what has it lets them
    /// through ([`keys_pass`](Self::keys_pass)), the document is not in design mode (they
    /// would move its caret) and no script listener may cancel `keydown` or `keypress`.
    pub(crate) fn compositor_keys(&self) -> bool {
        self.document
            .focus()
            .is_none_or(|n| self.keys_reach(n) && self.key_boxes(n).is_empty())
            && self.keys_free()
    }

    /// The scroll layer the scroll keys move on a compositor, and the CSS px of PageDown there
    /// (90% of its height): the innermost box the user can scroll vertically around the focused
    /// element, when the element lets the keys through ([`keys_reach`](Self::keys_reach)), every
    /// such box around it is a scroll layer (the view's key chain is the compositor's) and
    /// nothing else stops the keys ([`compositor_keys`](Self::compositor_keys)).
    pub(crate) fn compositor_key_box(&self) -> Option<(NodeId, f32)> {
        let Some(f) = self.document.focus() else {
            // A frame's document has the focus: its keys go to its own scroll layers.
            let path = self
                .subframes
                .focused_position()
                .map(|(path, _)| path)
                .or_else(|| self.focused_frame.clone())?;
            if self.document.design_mode() {
                return None;
            }
            let own = self.scroll_layers.get(path.first()?).map(|l| l.node);
            return self.subframes.compositor_key_box(&path, own);
        };
        if !self.keys_reach(f) || !self.keys_free() {
            return None;
        }
        let chain = self.key_boxes(f);
        let first = *chain.first()?;
        if !chain.iter().all(|n| self.scroll_layers.contains_key(n)) {
            return None;
        }
        Some((
            self.scroll_layers.get(&first)?.node,
            self.scrollers.get(&first)?.port.height * 0.9,
        ))
    }

    /// The scroll keys the focused element takes itself (`PaintSnapshot::keys_taken`): a form
    /// control's ([`crate::forms::taken_keys`]), in this document or a frame's (whose controls
    /// take the same keys, `frame_control_key` and `frame_form_key`).
    pub(crate) fn keys_taken(&self) -> crate::ScrollKeys {
        if let Some(n) = self.document.focus() {
            return crate::forms::taken_keys(&self.document, n);
        }
        self.subframes
            .focused_position()
            .and_then(|(path, node)| {
                let doc = self.subframes.frame_at(&path)?.document();
                Some(crate::forms::taken_keys(doc, node))
            })
            .unwrap_or_default()
    }

    /// No frame has the focus, the document is not in design mode and no script listener may
    /// cancel `keydown` or `keypress`.
    fn keys_free(&self) -> bool {
        self.focused_frame.is_none()
            && !self.subframes.has_focus()
            && !self.document.design_mode()
            && !self
                .script
                .as_ref()
                .is_some_and(|s| s.blocks_keys(&self.document))
    }

    /// Whether the scroll keys scroll with `node` focused: it is no `<summary>` or editable
    /// element (which take keys of their own). A link or an element with `tabindex` focused by
    /// a click, say, or a form control, which lets through the keys it does not take
    /// ([`crate::forms::taken_keys`], `PaintSnapshot::keys_taken`).
    fn keys_reach(&self, node: NodeId) -> bool {
        crate::details::disclosure_for_key(&self.document, node).is_none()
            && self.document.edit_host(node).is_none()
    }

    /// The boxes the user can scroll vertically around `node`, innermost first: what the scroll
    /// keys scroll before the page.
    fn key_boxes(&self, node: NodeId) -> Vec<NodeId> {
        let mut chain = self.container_chain(node, false);
        chain.retain(|n| self.scrollers.get(n).is_some_and(|c| c.user_y));
        chain
    }

    /// Where a wheel goes to a box rather than the page: the visible padding box (document CSS
    /// px) of each scroll container the user can scroll, and the visible border box of each
    /// `<iframe>` (its document takes the wheel first). `None` when one is placed where a
    /// compositor cannot tell (under a transform or in a `position: fixed` box), or past
    /// [`MAX_WHEEL_REGIONS`]. A container is left out when neither it nor a container around
    /// it can take a vertical wheel ([`takes_vertical_wheel`](Self::takes_vertical_wheel)):
    /// the view would pass such a wheel on to the page, and a compositor only takes vertical
    /// wheels. So is one nothing in which the pointer can hit
    /// ([`may_be_hit`](Self::may_be_hit): a hidden off-canvas menu). A box in a sticky box the
    /// rasterizer places comes with that box's shift
    /// ([`sticky_of`](Self::sticky_of)): it is that much lower. A box inside a scroll layer
    /// ([`scroll_layers`](Self::scroll_layers)) moves with it, so it stands for the region of
    /// the outermost such layer around it, which holds it wherever it is scrolled.
    pub(crate) fn wheel_regions(&self) -> Option<Vec<(lode_layout::Rect, RegionSpace)>> {
        let mut out = Vec::new();
        let boxes = self
            .scrollers
            .iter()
            .filter(|(_, c)| c.user_x || c.user_y)
            .filter(|(node, _)| {
                self.container_chain(**node, false)
                    .into_iter()
                    .any(|n| self.takes_vertical_wheel(n))
            })
            .filter(|(node, _)| self.may_be_hit(**node))
            .map(|(node, _)| {
                let outer = self
                    .document
                    .flat_ancestors(*node)
                    .filter(|a| self.scroll_layers.contains_key(a))
                    .last();
                let node = outer
                    .and_then(|a| self.scrollers.get_key_value(&a))
                    .map_or(node, |(a, _)| a);
                (node, self.frames.get(node))
            });
        // An iframe without a box takes no wheel, nor does one whose document has nothing to
        // scroll and no listener that may cancel one.
        let frames = self
            .frame_boxes
            .iter()
            .filter(|(n, _)| self.subframes.may_keep_wheels(**n))
            .map(|(node, f)| (node, Some(f)));
        for (node, f) in boxes.chain(frames) {
            let f = f?;
            if out.len() == MAX_WHEEL_REGIONS {
                return None;
            }
            let (r, space) = self.region_of(*node, f)?;
            // The boxes inside one scroll layer share its region.
            if r.width > 0.0 && r.height > 0.0 && !out.contains(&(r, space)) {
                out.push((r, space));
            }
        }
        // Where a script listener may cancel the wheel.
        out.extend(self.blocker_regions()?);
        (out.len() <= MAX_WHEEL_REGIONS).then_some(out)
    }

    /// Where the box `f` of `node` is painted, and in which space; `None` when that is not
    /// known.
    pub(crate) fn region_of(
        &self,
        node: NodeId,
        f: &lode_layout::ScrollFrame,
    ) -> Option<(lode_layout::Rect, RegionSpace)> {
        let in_page = || {
            self.sticky_of(node)
                .map_or(RegionSpace::Document, RegionSpace::Sticky)
        };
        if f.transformed || self.in_fixed(node) {
            // The bounds of the transformed box, in the viewport for a fixed one; its clips are
            // left out (they may be in another space), which can only give the view more wheels.
            let (m, fixed) = (*self.region_spaces.get(&node)?)?;
            let r = m.bounds_rect(f.port)?;
            let space = if fixed {
                RegionSpace::Viewport
            } else {
                in_page()
            };
            Some((r, space))
        } else {
            let r = match f.clip {
                Some(clip) => intersect_rect(f.port, clip),
                None => f.port,
            };
            Some((r, in_page()))
        }
    }

    /// The scroll containers whose content is painted unscrolled, for the rasterizer or a
    /// compositor to move ([`lode_paint::ScrollLayer`]): those the user can scroll and that
    /// can move, with no `background-attachment: local` layer, no scroll snapping, and nothing
    /// inside that the embedder or the layout places by the tree: an `<iframe>`, a focused
    /// control or editable element (its caret), a sticky box the rasterizer cannot place for
    /// the container's offset ([`lode_layout::scroller_stickies`]: one in a transformed box,
    /// placed sideways in a box that scrolls sideways, or holding a container) or a
    /// `content-visibility: auto` one (whose contents the paint leaves out for the offset unless
    /// the paint is the compositor's, [`lode_layout::compositor_sticky`]), another container
    /// the user can scroll that is not one of them itself (the view must take its wheels), or
    /// one that shows a bar its scroll groups cannot carry (`Page::bars_follow`; the others are
    /// painted in them, `Page::bar_scrolls`). Containers inside one move with it.
    /// Each comes with its offset; `offsets` must leave them out of the tree that is painted.
    /// So do the `<iframe>` elements of `frames` whose document a compositor can scroll
    /// (`FrameSet::scroll_layer`), when no container around one takes wheels: the paint puts
    /// their documents in scroll groups, and [`View::scroll_layer_to`](crate::View::scroll_layer_to)
    /// scrolls the document.
    pub(crate) fn scroll_layers(&self, frames: &NodeSet) -> NodeMap<lode_paint::ScrollLayer> {
        let scrolls =
            |c: &ScrollContainer| (c.user_x && c.max_x() > 0.0) || (c.user_y && c.max_y() > 0.0);
        let takes_wheels = |c: &ScrollContainer| {
            scrolls(c)
                || ((c.user_x || c.user_y)
                    && overscroll_of(&self.styles, c.node)
                        != (OverscrollBehavior::Auto, OverscrollBehavior::Auto))
        };
        // A frame whose document a compositor can scroll, in no box that takes the wheels it
        // passes on (the compositor passes them to the page).
        let mut out: NodeMap<lode_paint::ScrollLayer> = frames
            .iter()
            .filter(|&&n| {
                !self
                    .document
                    .flat_ancestors(n)
                    .any(|a| self.scrollers.get(&a).is_some_and(takes_wheels))
            })
            .filter_map(|&n| Some((n, self.subframes.scroll_layer(n)?)))
            .collect();
        if !self.scrollers.values().any(scrolls) {
            return out;
        }
        let mut blockers: Vec<NodeId> = frames.iter().copied().collect();
        // A focused control or editable element has a caret or a popup placed by the tree; a
        // link or an element with `tabindex` is painted with its focus ring like any other.
        blockers.extend(self.document.focus().filter(|&f| {
            crate::forms::takes_keys(&self.document, f) || self.document.edit_host(f).is_some()
        }));
        // A box inside that shows a bar, or that keeps a wheel it cannot use
        // (`overscroll-behavior` with nothing to scroll), needs the tree; one with nothing to
        // scroll (a code block that fits) is content like any other, and one that is a scroll
        // layer itself moves with this one (see below for one that is not).
        // A bar is painted in the scroll groups of the layers its box is in (`Bar::scrolls`),
        // unless the box is in too many or in a box that clips between them.
        let bars = self.bar_env.on;
        blockers.extend(
            self.scrollers
                .values()
                .filter(|c| {
                    (bars && (scrolls(c) || c.always_x || c.always_y) && !self.bars_follow(c.node))
                        || (!scrolls(c)
                            && overscroll_of(&self.styles, c.node)
                                != (OverscrollBehavior::Auto, OverscrollBehavior::Auto))
                })
                .map(|c| c.node),
        );
        if self.has_viewport_effects {
            // The contents of a `content-visibility: auto` box are left out for the offset
            // unless the paint is the compositor's, which keeps them all.
            let skips = !lode_layout::compositor_sticky(&self.layout, &|_| false);
            // A sticky box in a container is painted for the container's offset in its scroll
            // group when the paint is the compositor's and the rasterizer can move it
            // (`lode_layout::viewport_for_compositor_in`): not for a horizontal offset, and with
            // nothing inside placed apart from its paint (bars and wheel regions of containers,
            // which are placed for the page's offset, `Page::sticky_of`).
            for st in lode_layout::scroller_stickies(&self.layout) {
                let movable = !skips
                    && st.movable
                    && !(st.sideways
                        && self
                            .scrollers
                            .get(&st.scroller)
                            .is_some_and(|c| c.max_x() > 0.0))
                    && !self
                        .scrollers
                        .keys()
                        .any(|&c| self.document.flat_ancestors(c).any(|a| a == st.node));
                if !movable {
                    blockers.push(st.node);
                }
            }
            let mut stack: Vec<&LayoutBox> = self.layout.root.iter().collect();
            while let Some(b) = stack.pop() {
                if skips && b.style.content_visibility == lode_css::ContentVisibility::Auto {
                    blockers.extend(b.node);
                }
                stack.extend(b.children.iter());
                stack.extend(
                    b.lines
                        .iter()
                        .flat_map(|l| l.atomics.iter().map(|a| &a.layout)),
                );
            }
        }
        // A compositor would scroll such a box before a script listener that may cancel the
        // wheel sees it: those in an element with one, and those around it.
        blockers.extend(self.wheel_blockers.nodes());
        let mut blocked: HashSet<NodeId> = self
            .scrollers
            .keys()
            .copied()
            .filter(|&n| self.in_wheel_blocker(n))
            .collect();
        for n in blockers {
            for a in self.document.flat_ancestors(n) {
                if self.scrollers.contains_key(&a) {
                    blocked.insert(a);
                }
            }
        }
        // A compositor scrolls without snapping.
        let snapping: NodeSet = self.snaps.container_nodes().collect();
        let local = |node: NodeId| {
            self.styles.get(node).is_none_or(|style| {
                style
                    .background_layers
                    .iter()
                    .any(|l| l.attachment == lode_css::BackgroundAttachment::Local)
            })
        };
        // A box the user can scroll that is no scroll layer takes its wheels on the view, so
        // the boxes around it cannot be layers either (their compositor would take them).
        let kept: Vec<NodeId> = self
            .scrollers
            .iter()
            .filter(|&(&n, c)| {
                scrolls(c) && (blocked.contains(&n) || snapping.contains(&n) || local(n))
            })
            .map(|(&n, _)| n)
            .collect();
        for n in kept {
            for a in self.document.flat_ancestors(n) {
                if self.scrollers.contains_key(&a) {
                    blocked.insert(a);
                }
            }
        }
        for (&node, c) in &self.scrollers {
            if !scrolls(c) || blocked.contains(&node) || snapping.contains(&node) || local(node) {
                continue;
            }
            let (x, y) = c.clamp(self.offset(node));
            out.insert(
                node,
                lode_paint::ScrollLayer {
                    node,
                    offset: Point { x, y },
                    port: c.port,
                    max_x: if c.user_x { c.max_x() } else { 0.0 },
                    max_y: if c.user_y { c.max_y() } else { 0.0 },
                    chain: overscroll_of(&self.styles, node).1 == OverscrollBehavior::Auto,
                },
            );
        }
        out
    }

    /// The page's boxes as [`BarTree`] sees them.
    pub(crate) fn bar_tree(&self) -> BarTree<'_> {
        BarTree {
            document: &self.document,
            styles: &self.styles,
            scrollers: &self.scrollers,
            frames: &self.frames,
            layers: &self.scroll_layers,
        }
    }

    fn bars_follow(&self, node: NodeId) -> bool {
        self.bar_tree().bars_follow(node)
    }

    /// See [`BarTree::bar_scrolls`].
    pub(crate) fn bar_scrolls(
        &self,
        node: NodeId,
    ) -> Option<(crate::scrollbar::BarScrolls, Option<lode_layout::Rect>)> {
        self.bar_tree().bar_scrolls(node)
    }

    /// Whether a pointer can be over `node` or a box inside it: the hit map leaves out
    /// `visibility: hidden` and `pointer-events: none` boxes, so a wheel over a hidden
    /// off-canvas menu reaches what is under it. Past [`MAX_HIT_WALK`] nodes, assumed so.
    fn may_be_hit(&self, node: NodeId) -> bool {
        let mut seen = 0;
        self.document.flat_descendants(node).any(|n| {
            seen += 1;
            seen > MAX_HIT_WALK
                || self.styles.get(n).is_some_and(|s| {
                    s.visibility == lode_css::Visibility::Visible && s.pointer_events.hits()
                })
        })
    }

    /// Whether `node` or an ancestor is `position: fixed`.
    pub(crate) fn in_fixed(&self, node: NodeId) -> bool {
        std::iter::once(node)
            .chain(self.document.flat_ancestors(node))
            .any(|n| {
                self.styles
                    .get(n)
                    .is_some_and(|s| s.position == lode_css::Position::Fixed)
            })
    }

    /// The shift of the sticky box around `node` (or `node` itself) when the rasterizer places
    /// it ([`lode_layout::viewport_for_compositor`]): what it paints is that much lower than
    /// the tree has it.
    pub(crate) fn sticky_of(&self, node: NodeId) -> Option<lode_layout::StickyShift> {
        if self.sticky_shifts.is_empty() {
            return None;
        }
        std::iter::once(node)
            .chain(self.document.flat_ancestors(node))
            .find_map(|n| self.sticky_shifts.get(&n).copied())
    }

    /// Whether a vertical wheel over scroll container `node` can stop there rather than chain on
    /// to the page ([`View::scroll_chain`]): the user can scroll it vertically and it can move,
    /// or its `overscroll-behavior-y` keeps the wheel at its end.
    pub(crate) fn takes_vertical_wheel(&self, node: NodeId) -> bool {
        self.scrollers.get(&node).is_some_and(|c| {
            c.user_y
                && (c.max_y() > 0.0
                    || overscroll_of(&self.styles, node).1 != OverscrollBehavior::Auto)
        })
    }

    /// Whether the display list is not right for the current scroll offset or depends on the
    /// vertical one, so a scroll paints again: sticky boxes the last paint placed for its offset (at
    /// another horizontal offset, also those left to the rasterizer), or `content-visibility: auto`
    /// boxes.
    pub(crate) fn paint_follows_scroll(&self) -> bool {
        self.has_viewport_effects && (!self.sticky_on_raster || self.painted_x != self.scroll_x)
    }

    /// The viewport's scrollbar is painted for the current offset and a compositor cannot move
    /// it by itself ([`viewport_thumb`](Self::viewport_thumb)).
    pub(crate) fn viewport_bar_moves(&self) -> bool {
        self.bars.last().is_some_and(|b| b.owner.is_none()) && self.viewport_thumb().is_none()
    }

    /// The thumb of the page's scrollbar when it could move without the rest of the list: the
    /// viewport's vertical bar, whose thumb is the list's last item (its track and a horizontal
    /// bar are fixed groups). A compositor then moves that item ([`crate::ScrollThumb::items`])
    /// itself; container bars do not depend on the page's offset.
    pub(crate) fn viewport_thumb(&self) -> Option<crate::ScrollThumb> {
        let bar = self.bars.last().filter(|b| b.owner.is_none())?;
        (bar.vertical && !self.paint_follows_scroll() && self.bar_items > 0).then(|| {
            crate::ScrollThumb {
                items: 1,
                ratio: bar.travel_ratio(),
            }
        })
    }

    /// See [`lode_layout::viewport_user_scrolls`].
    pub(crate) fn user_scrolls(&self) -> (bool, bool) {
        lode_layout::viewport_user_scrolls(&self.document, &self.styles)
    }

    pub(crate) fn max_scroll_x(&self) -> f32 {
        lode_layout::scroll_range(self.layout.document_width, self.layout.viewport.width)
    }

    /// Refresh containers, sticky state and snap positions, then clamp surviving offsets.
    /// `scroll_y` is the viewport's vertical offset, for scroll-state queries. A container
    /// that was snapped to a target stays on it when the layout moved it, and otherwise
    /// snaps to the nearest position (CSS Scroll Snap 1 §5.4); the jump is immediate.
    pub(crate) fn refresh_scroll(&mut self, scroll_y: f32) -> RefreshScroll {
        let old_snaps = std::mem::take(&mut self.snaps);
        let old_offsets = self.offsets.clone();
        let old_viewport = (self.scroll_x, scroll_y);
        self.scroll_x = clamp_offset(self.scroll_x, self.max_scroll_x());
        self.has_viewport_effects = lode_layout::has_viewport_effects(&self.layout);
        let list = lode_layout::scroll_containers(&self.layout);
        self.scroll_order = list.iter().map(|c| c.node).collect();
        self.scrollers = list.into_iter().map(|c| (c.node, c)).collect();
        let scrollers = &self.scrollers;
        self.offsets.retain(|n, off| match scrollers.get(n) {
            Some(c) => {
                *off = c.clamp(*off);
                *off != (0.0, 0.0)
            }
            None => false,
        });
        let root = self.document.document_element();
        self.scroll_dirs
            .retain(|n, _| Some(*n) == root || scrollers.contains_key(n));
        let targeted = self.document.target().or_else(|| {
            let fragment = self.url.fragment().filter(|f| !f.is_empty())?;
            crate::fragment::indicated_element(&self.document, fragment)
        });
        let new_snaps = build_snaps(
            &self.styles,
            &self.document,
            &self.layout,
            scrollers,
            (self.layout.viewport.width, self.layout.viewport.height),
            true,
            targeted,
        );
        let max_y =
            lode_layout::scroll_range(self.layout.document_height, self.layout.viewport.height);
        let mut viewport = (self.scroll_x, clamp_offset(scroll_y, max_y));
        let moved = SnapData::resnap(
            &old_snaps,
            &new_snaps,
            (&old_offsets, old_viewport),
            &mut self.offsets,
            &mut viewport,
            scrollers,
            (self.document.focus(), targeted),
        );
        self.scroll_x = viewport.0;
        self.snaps = new_snaps;
        let moved_any = !moved.is_empty();
        for key in moved {
            self.smooth.cancel_key(key);
        }
        let scroll_y = viewport.1;
        self.apply_reveal();
        self.refresh_find();
        if self.author.iter().any(|s| s.has_scroll_state_queries()) {
            let view = crate::ScrollView {
                scroll_x: self.scroll_x,
                scroll_y,
                offsets: Some(&self.offsets),
                snaps: Some(&self.snaps),
                dirs: Some(&self.scroll_dirs),
            };
            let current = crate::container_sizes(&self.document, &self.styles, &self.layout, view);
            if self
                .styles
                .container_sizes()
                .is_none_or(|old| *old != current)
            {
                self.dirty.restyle_all();
            }
        }
        RefreshScroll {
            scroll_y,
            moved: moved_any,
        }
    }

    /// Recomputes the scroll-driven animation overrides from the current layout, scrollers and
    /// scroll offsets (the viewport uses `scroll_y`). Returns whether they changed: the elements
    /// they changed for are marked to be restyled.
    pub(crate) fn refresh_scroll_animations(
        &mut self,
        scroll_y: f32,
        viewport: lode_layout::Size,
    ) -> bool {
        if !self.transitions.has_scroll_timelines() {
            return false;
        }
        let max_x = lode_layout::scroll_range(self.layout.document_width, viewport.width);
        let max_y = lode_layout::scroll_range(self.layout.document_height, viewport.height);
        let mut timelines = Vec::with_capacity(self.scrollers.len() + 1);
        timelines.push(lode_css::ScrollTimelineState {
            node: None,
            offset_x: self.scroll_x,
            offset_y: scroll_y,
            range_x: max_x,
            range_y: max_y,
        });
        for (&node, c) in &self.scrollers {
            let (ox, oy) = self.offsets.get(&node).copied().unwrap_or((0.0, 0.0));
            timelines.push(lode_css::ScrollTimelineState {
                node: Some(node),
                offset_x: ox,
                offset_y: oy,
                range_x: c.max_x(),
                range_y: c.max_y(),
            });
        }
        // Geometry for view() timelines and named view timelines.
        let subjects = self.transitions.view_subjects(&self.document, &self.styles);
        let candidates: NodeSet = subjects.iter().copied().collect();
        let frames = lode_layout::box_frames(&self.layout, &candidates);
        let mut views = Vec::with_capacity(subjects.len());
        for subject in subjects {
            let Some(frame) = frames.get(&subject) else {
                continue;
            };
            let mut scroller: Option<NodeId> = None;
            let mut cur = self.document.flat_parent(subject);
            let mut guard = 0;
            while let Some(p) = cur {
                guard += 1;
                if guard > 4096 {
                    break;
                }
                if self.scrollers.contains_key(&p) {
                    scroller = Some(p);
                    break;
                }
                cur = self.document.flat_parent(p);
            }
            let (px, py, pw, ph, ox, oy, rx, ry) = match scroller {
                Some(s) => {
                    let c = &self.scrollers[&s];
                    let (ox, oy) = self.offsets.get(&s).copied().unwrap_or((0.0, 0.0));
                    (
                        c.port.x,
                        c.port.y,
                        c.port.width,
                        c.port.height,
                        ox,
                        oy,
                        c.max_x(),
                        c.max_y(),
                    )
                }
                None => (
                    0.0,
                    0.0,
                    viewport.width,
                    viewport.height,
                    0.0,
                    scroll_y,
                    max_x,
                    max_y,
                ),
            };
            let r = frame.port;
            views.push(lode_css::ViewTimelineState {
                subject,
                scroller,
                offset_x: ox,
                offset_y: oy,
                range_x: rx,
                range_y: ry,
                port_x: px,
                port_y: py,
                port_width: pw,
                port_height: ph,
                subject_x: r.x,
                subject_y: r.y,
                subject_width: r.width,
                subject_height: r.height,
            });
        }
        let changed =
            self.transitions
                .set_timelines(&self.document, &self.styles, &timelines, &views);
        for &node in &changed {
            self.dirty.animate_element(&self.document, node);
        }
        !changed.is_empty()
    }

    /// Snaps the scroll containers whose offset changed since `before`; returns whether
    /// an offset changed. The caller rebuilds painting.
    pub(crate) fn snap_containers(
        &mut self,
        before: &NodeMap<(f32, f32)>,
        directional: bool,
    ) -> bool {
        snap_offsets(
            &self.snaps,
            &self.scrollers,
            &mut self.offsets,
            before,
            directional,
        )
    }

    pub(crate) fn offset(&self, node: NodeId) -> (f32, f32) {
        self.offsets.get(&node).copied().unwrap_or((0.0, 0.0))
    }

    /// Sets the offset of `node` (clamped); returns the offset now in effect, `None` when `node`
    /// is not a scroll container. The caller rebuilds painting when it changed.
    pub(crate) fn set_offset(&mut self, node: NodeId, to: (f32, f32)) -> Option<(f32, f32)> {
        let c = self.scrollers.get(&node)?;
        let to = c.clamp(to);
        if to == (0.0, 0.0) {
            self.offsets.remove(&node);
        } else {
            self.offsets.insert(node, to);
        }
        Some(to)
    }

    /// [`Page::set_offset`] for a relative scroll (a wheel, key or scrollbar move): records its
    /// physical direction for `scroll-state(scrolled)` queries when the offset moved.
    pub(crate) fn set_offset_relative(
        &mut self,
        node: NodeId,
        to: (f32, f32),
    ) -> Option<(f32, f32)> {
        let before = self.offset(node);
        let now = self.set_offset(node, to)?;
        if now != before {
            note_relative_scroll(&mut self.scroll_dirs, Some(node), before, now);
        }
        Some(now)
    }

    /// The scroll containers among the ancestors-or-self of `node` (`strict`: ancestors only),
    /// innermost first.
    pub(crate) fn container_chain(&self, node: NodeId, strict: bool) -> Vec<NodeId> {
        let doc = &self.document;
        let mut out = Vec::new();
        let mut cur = if strict {
            doc.flat_parent(node)
        } else {
            Some(node)
        };
        while let Some(n) = cur {
            if self.scrollers.contains_key(&n) {
                out.push(n);
            }
            cur = doc.flat_parent(n);
        }
        out
    }
}

/// Where a wheel region ([`Page::wheel_regions`]) is: in the document, lower by a sticky box's
/// shift, or in the viewport (in a fixed box).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum RegionSpace {
    Document,
    Sticky(lode_layout::StickyShift),
    Viewport,
}

/// Where a box is painted: the matrix from the tree's coordinates to document px, or to
/// viewport px when it is in a fixed box (`true`).
pub(crate) type PaintSpace = (lode_paint::Matrix, bool);

/// The [`PaintSpace`] of the box of each of `nodes` in `tree` (the last box of an element with
/// several), `None` for one under a transform that cannot be painted.
pub(crate) fn paint_spaces(tree: &LayoutTree, nodes: &NodeSet) -> NodeMap<Option<PaintSpace>> {
    use lode_paint::Matrix;
    let mut out = NodeMap::default();
    // (box, document position of its parent's content-box origin, the parent's space, whether a
    // box around it holds the fixed boxes in it)
    let mut stack: Vec<(&LayoutBox, Point, Option<PaintSpace>, bool)> = tree
        .root
        .iter()
        .map(|b| (b, Point::default(), Some((Matrix::IDENTITY, false)), false))
        .collect();
    while let Some((b, frame, parent, held)) = stack.pop() {
        // A fixed box is placed against the viewport, unless a box around it holds it.
        let base = if b.style.position == lode_css::Position::Fixed && !held {
            Some((Matrix::IDENTITY, true))
        } else {
            parent
        };
        let space = if !b.style.has_transform() {
            base
        } else {
            let bb = lode_layout::placed(b, frame).border_box();
            base.and_then(|(m, fixed)| {
                lode_paint::transform::box_matrix(&b.style, bb).map(|t| (m.compose(t), fixed))
            })
        };
        if let Some(n) = b.node.filter(|n| nodes.contains(n)) {
            out.insert(n, space);
        }
        let own = lode_layout::content_origin(b, frame);
        let held = held || lode_layout::holds_fixed(b);
        for line in b.lines.iter().rev() {
            for a in line.atomics.iter().rev() {
                stack.push((&a.layout, own, space, held));
            }
        }
        for c in b.children.iter().rev() {
            stack.push((c, own, space, held));
        }
    }
    out
}

/// Whether the box of one of `nodes` is in (or is) a box at `paths` in `tree`.
pub(crate) fn holds_any<'a>(
    tree: &LayoutTree,
    paths: impl Iterator<Item = &'a lode_layout::BoxPath>,
    nodes: &NodeMap<Option<PaintSpace>>,
) -> bool {
    let mut stack: Vec<_> = paths.filter_map(|p| p.boxes(tree).last()).collect();
    while let Some(b) = stack.pop() {
        if b.node.is_some_and(|n| nodes.contains_key(&n)) {
            return true;
        }
        let atomics = b.lines.iter().flat_map(|l| &l.atomics);
        stack.extend(atomics.map(|a| &a.layout));
        stack.extend(b.children.iter());
    }
    false
}

/// Whether `node` is painted in the viewport's coordinates: it or an ancestor is a fixed box
/// that no transformed (or otherwise containing) ancestor holds.
pub(crate) fn pinned(doc: &lode_dom::Document, styles: &StyledDocument, node: NodeId) -> bool {
    let mut pinned = false;
    for n in std::iter::once(node).chain(doc.flat_ancestors(node)) {
        let Some(s) = styles.get(n) else { continue };
        let holds = s.has_transform()
            || !s.filter.is_empty()
            || !s.backdrop_filter.is_empty()
            || s.perspective.is_some()
            || s.has_layout_containment()
            || s.will_change_containing_block();
        pinned = (pinned && !holds) || s.position == lode_css::Position::Fixed;
    }
    pinned
}

/// `item`, a part of a [`pinned`] box, in a fixed group of its own.
pub(crate) fn pinned_item(item: lode_paint::DisplayItem) -> [lode_paint::DisplayItem; 3] {
    [
        lode_paint::DisplayItem::PushFixed,
        item,
        lode_paint::DisplayItem::PopFixed,
    ]
}

pub(crate) fn moves(off: f32, max: f32, delta: f32) -> bool {
    (delta > 0.0 && off < max) || (delta < 0.0 && off > 0.0)
}

/// Records the physical direction of a relative scroll from `before` to `after` under `key`
/// for `scroll-state(scrolled)` queries. Absent when nothing moved.
pub(crate) fn note_relative_scroll(
    dirs: &mut NodeMap<u8>,
    key: Option<NodeId>,
    before: (f32, f32),
    after: (f32, f32),
) {
    if let Some(key) = key {
        let d = lode_layout::scrolled_direction(before, after);
        if d != 0 {
            dirs.insert(key, d);
        }
    }
}

/// The `overscroll-behavior-x` / `-y` of `node` (CSS Overscroll 1 §3): whether scrolling
/// past its end chains to its ancestors. A node without a style does not block chaining.
pub(crate) fn overscroll_of(
    styles: &StyledDocument,
    node: NodeId,
) -> (OverscrollBehavior, OverscrollBehavior) {
    styles
        .get(node)
        .map_or((OverscrollBehavior::Auto, OverscrollBehavior::Auto), |s| {
            (s.overscroll_x, s.overscroll_y)
        })
}

impl View {
    /// Rebuilds painting after offsets changed and asks for a frame.
    pub(crate) fn offsets_changed(&mut self) {
        let scroll_y = self.scroll_y;
        let size = self.viewport.css_size();
        let mut anim_changed = false;
        let mut state_changed = false;
        if let Some(page) = self.page.as_mut() {
            anim_changed = page.refresh_scroll_animations(scroll_y, size);
            if page.author.iter().any(|s| s.has_scroll_state_queries()) {
                page.dirty.restyle_all();
                state_changed = true;
            }
            page.rebuild_paint(scroll_y);
            self.counters.display_list_builds += 1;
        }
        if anim_changed || state_changed {
            self.flush_rendering(false);
        }
        self.invalidate_frame();
    }

    /// Records the direction of a relative viewport scroll from `before` to `after` for
    /// `scroll-state(scrolled)` queries on the root element.
    pub(crate) fn note_viewport_scroll(&mut self, before: (f32, f32), after: (f32, f32)) {
        if before == after {
            return;
        }
        if let Some(page) = self.page.as_mut() {
            let root = page.document.document_element();
            note_relative_scroll(&mut page.scroll_dirs, root, before, after);
        }
    }

    /// Scrolls, per axis, the first container of `chain` (innermost first) that is user
    /// scrollable on that axis and can move in the direction of the delta. Returns the part of
    /// `(dx, dy)` nobody took (a taken axis is 0).
    pub(crate) fn scroll_chain(&mut self, chain: &[NodeId], dx: f32, dy: f32) -> (f32, f32) {
        let Some(page) = self.page.as_mut() else {
            return (dx, dy);
        };
        let (mut rest_x, mut rest_y) = (dx, dy);
        let mut changed = false;
        for &n in chain {
            let Some(c) = page.scrollers.get(&n).copied() else {
                continue;
            };
            let (ox, oy) = page.offset(n);
            let (obs_x, obs_y) = overscroll_of(&page.styles, n);
            let mut to = (ox, oy);
            if rest_x != 0.0 && c.user_x {
                if moves(ox, c.max_x(), rest_x) {
                    to.0 = ox + rest_x;
                    rest_x = 0.0;
                } else if obs_x != OverscrollBehavior::Auto {
                    // `contain` / `none`: the container at its end keeps the delta.
                    rest_x = 0.0;
                }
            }
            if rest_y != 0.0 && c.user_y {
                if moves(oy, c.max_y(), rest_y) {
                    to.1 = oy + rest_y;
                    rest_y = 0.0;
                } else if obs_y != OverscrollBehavior::Auto {
                    rest_y = 0.0;
                }
            }
            if to != (ox, oy) {
                page.set_offset_relative(n, to);
                changed = true;
            }
            if rest_x == 0.0 && rest_y == 0.0 {
                break;
            }
        }
        if changed {
            self.offsets_changed();
        }
        (rest_x, rest_y)
    }

    /// `InputEvent::WheelAt`.
    pub(crate) fn wheel_at(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        if !(dx.is_finite() && dy.is_finite()) {
            return;
        }
        let before = self
            .page
            .as_ref()
            .map(|p| p.offsets.clone())
            .unwrap_or_default();
        let before_y = self.scroll_y;
        let located = self.locate(x, y);
        let mut rest = (dx, dy);
        // A frame under the pointer scrolls first (the innermost one that can move, its own
        // containers before itself); what it does not take chains on here.
        if rest != (0.0, 0.0)
            && let Some((node, local, _)) = &located
            && let Some(page) = self.page.as_mut()
        {
            let (fx, fy) = page.subframes.wheel(*node, *local, dx, dy);
            if (fx, fy) != (dx, dy) {
                // The frames' display lists changed (the page's holds a copy).
                self.offsets_changed();
                rest = (fx, fy);
                if rest == (0.0, 0.0) {
                    return;
                }
            }
        }
        let chain = located
            .and_then(|(node, _, _)| self.page.as_ref().map(|p| p.container_chain(node, false)))
            .unwrap_or_default();
        let (rest_x, rest_y) = self.scroll_chain(&chain, rest.0, rest.1);
        self.scroll_viewport_step(rest_x, rest_y);
        self.snap_after_scroll(&before, before_y);
    }

    /// Snaps the containers and the viewport whose offset changed since `before` (the
    /// viewport from `before_y`), stopping at `scroll-snap-stop: always` positions crossed
    /// in the direction of the scroll. Rebuilds painting when an offset changed.
    pub(crate) fn snap_after_scroll(&mut self, before: &NodeMap<(f32, f32)>, before_y: f32) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let mut changed = page.snap_containers(before, true);
        let before = (0.0, before_y);
        let after = (0.0, self.scroll_y);
        if before != after {
            let snapped = page.snaps.snap(None, before, after, true);
            let max = lode_layout::scroll_range(
                page.layout.document_height,
                self.viewport.css_size().height,
            );
            let to = clamp_offset(snapped.1, max);
            if to != self.scroll_y {
                self.scroll_y = to;
                changed = true;
            }
        }
        if changed {
            self.offsets_changed();
        }
    }

    /// The page offset nearest to `y` among the viewport's snap positions (clamped to the
    /// document), for fragment navigation before the offset is applied.
    pub(crate) fn snap_viewport_y(&self, y: f32) -> f32 {
        let Some(page) = self.page.as_ref() else {
            return y;
        };
        let max =
            lode_layout::scroll_range(page.layout.document_height, self.viewport.css_size().height);
        let y = clamp_offset(y, max);
        clamp_offset(page.snaps.snap_nearest(None, (0.0, y)).1, max)
    }

    /// Snaps the page viewport to the nearest snap position to its current offset (fragment
    /// navigation and scroll-into-view); returns whether it moved.
    pub(crate) fn snap_viewport_nearest(&mut self) -> bool {
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        let max =
            lode_layout::scroll_range(page.layout.document_height, self.viewport.css_size().height);
        let after = (0.0, clamp_offset(self.scroll_y, max));
        let to = clamp_offset(page.snaps.snap_nearest(None, after).1, max);
        if to != self.scroll_y {
            self.scroll_y = to;
            self.offsets_changed();
            true
        } else {
            false
        }
    }

    /// The user-scrollable (vertically) containers around the focused element, innermost first;
    /// empty without focus.
    pub(crate) fn key_scroll_chain(&self) -> Vec<NodeId> {
        let Some(page) = self.page.as_ref() else {
            return Vec::new();
        };
        let Some(focus) = page.document.focus() else {
            return Vec::new();
        };
        let mut chain = page.container_chain(focus, false);
        chain.retain(|n| page.scrollers.get(n).is_some_and(|c| c.user_y));
        chain
    }

    /// The distance of a page-size key scroll for `chain`.
    pub(crate) fn key_page_px(&self, chain: &[NodeId]) -> f32 {
        let h = chain
            .first()
            .and_then(|n| self.page.as_ref()?.scrollers.get(n))
            .map_or(self.viewport.css_size().height, |c| c.port.height);
        h * 0.9
    }

    /// One directional step by the user, on the axes the page lets them scroll. Vertical
    /// snapping is applied together with the containers in snap_after_scroll, which also
    /// handles vertical-only host gestures.
    pub(crate) fn scroll_viewport_step(&mut self, dx: f32, dy: f32) {
        let Some(p) = self.page.as_ref() else { return };
        let user = p.user_scrolls();
        let (dx, dy) = (if user.0 { dx } else { 0. }, if user.1 { dy } else { 0. });
        if dx == 0. && dy == 0. {
            return;
        }
        let before = (p.scroll_x, self.scroll_y);
        let after = (
            (p.scroll_x + dx).clamp(0., p.max_scroll_x()),
            self.scroll_y + dy,
        );
        let dx = p.snaps.snap(None, before, after, true).0 - before.0;
        self.scroll_viewport_by_kind(dx, dy, true);
    }

    pub(crate) fn reveal_viewport_x(&mut self, rect: Rect) {
        let pad = self.viewport_padding();
        let x = self.scroll_x();
        let width = (self.viewport.css_size().width - pad.left - pad.right).max(0.);
        let dx = delta(rect.x, rect.width, x + pad.left, width, false);
        if let Some(p) = self.page.as_ref() {
            let after = ((x + dx).clamp(0., p.max_scroll_x()), self.scroll_y);
            let to = p.snaps.snap_nearest(None, after).0;
            self.scroll_viewport_by(to - x, 0.);
        }
    }

    /// A key scroll by `dy`: through `chain` (see [`View::scroll_chain`]), then the page.
    pub(crate) fn key_scroll_by(&mut self, chain: &[NodeId], dy: f32) {
        self.key_scroll_by_xy(chain, 0., dy);
    }

    pub(crate) fn key_scroll_by_xy(&mut self, chain: &[NodeId], dx: f32, dy: f32) {
        let before = self
            .page
            .as_ref()
            .map(|p| p.offsets.clone())
            .unwrap_or_default();
        let before_y = self.scroll_y;
        let (rx, ry) = self.scroll_chain(chain, dx, dy);
        self.scroll_viewport_step(rx, ry);
        self.snap_after_scroll(&before, before_y);
    }

    /// Home / End: the innermost container of `chain` jumps to its start or end (no chaining);
    /// without one the page does.
    pub(crate) fn key_scroll_edge(&mut self, chain: &[NodeId], end: bool) {
        let before = self
            .page
            .as_ref()
            .map(|p| p.offsets.clone())
            .unwrap_or_default();
        let before_y = self.scroll_y;
        let Some(&n) = chain.first() else {
            let dy = if end {
                self.document_height()
            } else {
                -self.scroll_y
            };
            let user_y = self.page.as_ref().is_some_and(|p| p.user_scrolls().1);
            self.scroll_viewport_by_kind(0., if user_y { dy } else { 0. }, false);
            self.snap_after_scroll(&before, before_y);
            return;
        };
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let Some(c) = page.scrollers.get(&n).copied() else {
            return;
        };
        let old = page.offset(n);
        let new = page
            .set_offset(n, (old.0, if end { c.max_y() } else { 0.0 }))
            .unwrap_or(old);
        if new != old {
            self.offsets_changed();
            self.snap_after_scroll(&before, before_y);
        }
    }

    /// Scrolls the ancestors of `node` (all scroll containers around it, inner to outer) so that
    /// `rect`, its box in unscrolled layout coordinates, becomes visible in each: `top` aligns
    /// its top edge to the container's (a fragment target), otherwise the least movement is
    /// made (focus). Returns the rect where it now is in document coordinates, for the page to
    /// scroll to. The scroll snap area of `node` (its `scroll-margin` included) is aligned, and
    /// each container offers its optimal viewing region (its `scroll-padding` insets it).
    pub(crate) fn reveal_in_containers(&mut self, node: NodeId, rect: Rect, top: bool) -> Rect {
        let Some(page) = self.page.as_mut() else {
            return rect;
        };
        let chain = page.container_chain(node, true);
        let offsets: Vec<(f32, f32)> = chain.iter().map(|&n| page.offset(n)).collect();
        let mut cur = snap_area(&page.styles, node, rect);
        for o in &offsets {
            cur.x -= o.0;
            cur.y -= o.1;
        }
        let mut changed = false;
        for (i, &n) in chain.iter().enumerate() {
            let Some(c) = page.scrollers.get(&n).copied() else {
                continue;
            };
            // The container itself sits where the containers outside it have scrolled it to.
            let region = viewing_region(&page.styles, &c);
            let (mut px, mut py) = (region.x, region.y);
            for o in &offsets[i + 1..] {
                px -= o.0;
                py -= o.1;
            }
            let port = Rect {
                x: px,
                y: py,
                ..region
            };
            let ddx = if c.scrolls_x {
                delta(cur.x, cur.width, port.x, port.width, false)
            } else {
                0.0
            };
            let ddy = if c.scrolls_y {
                delta(cur.y, cur.height, port.y, port.height, top)
            } else {
                0.0
            };
            let old = page.offset(n);
            let mut new = page
                .set_offset(n, (old.0 + ddx, old.1 + ddy))
                .unwrap_or(old);
            if new != old {
                let snapped = c.clamp(page.snaps.snap(Some(n), old, new, false));
                if snapped != new {
                    new = page.set_offset(n, snapped).unwrap_or(new);
                }
            }
            cur.x -= new.0 - old.0;
            cur.y -= new.1 - old.1;
            changed |= new != old;
        }
        if changed {
            self.offsets_changed();
        }
        cur
    }

    /// The px the viewport's optimal viewing region is inset by: the root element's
    /// `scroll-padding` (percentages of the viewport width and height).
    pub(crate) fn viewport_padding(&self) -> Edges<f32> {
        let Some(page) = self.page.as_ref() else {
            return Edges::all(0.0);
        };
        let size = self.viewport.css_size();
        page.document
            .document_element()
            .and_then(|root| page.styles.get(root))
            .map_or(Edges::all(0.0), |s| Edges {
                top: padding_px(s.scroll_padding.top.clone(), size.height),
                right: padding_px(s.scroll_padding.right.clone(), size.width),
                bottom: padding_px(s.scroll_padding.bottom.clone(), size.height),
                left: padding_px(s.scroll_padding.left.clone(), size.width),
            })
    }

    /// The scroll offset `(x, y)` of the scroll container generated by `node`: `None` when it
    /// has no scroll container box (`overflow` other than `hidden`, `scroll` or `auto`, no box,
    /// or an unknown handle).
    pub fn scroll_offset_of(&self, node: NodeHandle) -> Option<(f32, f32)> {
        let page = self.page.as_ref()?;
        let id = node.resolve(&page.document)?;
        page.scrollers.get(&id)?;
        Some(page.offset(id))
    }

    /// Scrolls the container generated by `node` to `(x, y)` (clamped to its scrollable
    /// overflow area; also for `overflow: hidden`, which the user cannot scroll). Returns the
    /// offset now in effect, `None` when `node` is not a scroll container.
    pub fn set_scroll_offset_of(&mut self, node: NodeHandle, x: f32, y: f32) -> Option<(f32, f32)> {
        let page = self.page.as_mut()?;
        let id = node.resolve(&page.document)?;
        let before = page.offset(id);
        let now = page.set_offset(id, (x, y))?;
        if now != before {
            self.offsets_changed();
        }
        Some(now)
    }

    /// Adopts the offset `(x, y)` (CSS px) a compositor scrolled the container of a scroll
    /// layer (`lode_paint::ScrollLayer::node`, from `PaintSnapshot::display_list`) to, as the
    /// user's wheel would have; a non-finite axis keeps its offset. For an `<iframe>`, its
    /// document scrolls; for an alias ([`NodeId::is_alias`]), the scroll container of a
    /// frame's document it names. Nothing happens for a node that is no longer a scroll
    /// container or iframe of this page, or an alias that names none.
    pub fn scroll_layer_to(&mut self, node: NodeId, x: f32, y: f32) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        // A scroll container in a frame's document (`FrameSet::set_layers`).
        if node.is_alias() {
            if page.subframes.scroll_inner_to(node, x, y) {
                self.offsets_changed();
            }
            return;
        }
        if !page.document.contains(node) {
            return;
        }
        // An `<iframe>` whose document is the layer.
        if !page.scrollers.contains_key(&node) {
            if page.subframes.scroll_layer_to(node, x, y) {
                self.offsets_changed();
            }
            return;
        }
        let before = page.offset(node);
        let x = if x.is_finite() { x } else { before.0 };
        let y = if y.is_finite() { y } else { before.1 };
        if page
            .set_offset_relative(node, (x, y))
            .is_some_and(|now| now != before)
        {
            self.offsets_changed();
        }
    }
}

/// The scroll distance that brings `[start, start + len)` into `[p_start, p_start + p_len)`:
/// the start edge aligned when `align_start`, else the nearest edge (a range longer than the
/// port is aligned to the start).
pub(crate) fn delta(start: f32, len: f32, p_start: f32, p_len: f32, align_start: bool) -> f32 {
    if align_start || start < p_start || len > p_len {
        start - p_start
    } else if start + len > p_start + p_len {
        start + len - (p_start + p_len)
    } else {
        0.0
    }
}

/// What places the bars of a document's scroll containers in the scroll groups around them
/// (`Bar::scrolls`): the page's, or an iframe document's whose containers are scroll layers
/// inside it (`FrameSet::set_layers`).
pub(crate) struct BarTree<'a> {
    pub document: &'a lode_dom::Document,
    pub styles: &'a lode_css::StyledDocument,
    pub scrollers: &'a NodeMap<ScrollContainer>,
    /// The containers' ports and clips in the tree that is painted.
    pub frames: &'a NodeMap<lode_layout::ScrollFrame>,
    /// The containers painted in scroll groups.
    pub layers: &'a NodeMap<lode_paint::ScrollLayer>,
}

impl BarTree<'_> {
    /// Whether the bars of the scroll container `node` can be painted in the scroll groups of
    /// the containers around it (`BarTree::bar_scrolls`), up to a `position: fixed` box: there
    /// are at most [`MAX_BAR_SCROLLS`](crate::scrollbar::MAX_BAR_SCROLLS) of them, and no box
    /// that clips without being one is between two of them (its clip would move with the
    /// outer one's scroll in a way the bar's clips cannot say).
    pub(crate) fn bars_follow(&self, node: NodeId) -> bool {
        let (mut around, mut clipped) = (0, false);
        for a in self.document.flat_ancestors(node) {
            let Some(style) = self.styles.get(a) else {
                continue;
            };
            if style.position == lode_css::Position::Fixed {
                break;
            }
            if self.scrollers.contains_key(&a) {
                around += 1;
                if clipped || around > crate::scrollbar::MAX_BAR_SCROLLS {
                    return false;
                }
            } else if style.overflow_x.clips() || style.overflow_y.clips() {
                clipped = true;
            }
        }
        true
    }

    /// The scroll layers the scroll container `node` is in, outermost first, each with the
    /// clip painted around its scroll group, and the clip inside the innermost one: where its
    /// bars are painted (`Bar::scrolls`). `None` when it is in none, or in more than
    /// [`MAX_BAR_SCROLLS`](crate::scrollbar::MAX_BAR_SCROLLS). The clips are the padding boxes
    /// of the containers between them (`BarTree::bars_follow` keeps other clipping boxes out), in
    /// the tree that is painted, where the layers are not scrolled.
    pub(crate) fn bar_scrolls(
        &self,
        node: NodeId,
    ) -> Option<(crate::scrollbar::BarScrolls, Option<lode_layout::Rect>)> {
        let meet = |a: Option<lode_layout::Rect>, b: lode_layout::Rect| {
            Some(a.map_or(b, |a| {
                let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
                let (x1, y1) = (
                    (a.x + a.width).min(b.x + b.width),
                    (a.y + a.height).min(b.y + b.height),
                );
                lode_layout::Rect {
                    x: x0,
                    y: y0,
                    width: (x1 - x0).max(0.0),
                    height: (y1 - y0).max(0.0),
                }
            }))
        };
        // Innermost first: each layer with the clip of the containers between it and the next
        // one out (its own port included).
        let mut levels: Vec<(Option<lode_layout::Rect>, lode_paint::ScrollLayer)> = Vec::new();
        let (mut acc, mut inner) = (None, None);
        let mut outermost = None;
        for a in self.document.flat_ancestors(node) {
            if self
                .styles
                .get(a)
                .is_some_and(|s| s.position == lode_css::Position::Fixed)
            {
                break;
            }
            let Some(f) = self.frames.get(&a) else {
                continue;
            };
            match self.layers.get(&a) {
                Some(layer) if self.scrollers.contains_key(&a) => {
                    match levels.last_mut() {
                        Some(last) => last.0 = acc,
                        None => inner = acc,
                    }
                    levels.push((None, *layer));
                    acc = Some(f.port);
                    outermost = Some(f);
                }
                _ => acc = meet(acc, f.port),
            }
        }
        let f = outermost?;
        if levels.len() > crate::scrollbar::MAX_BAR_SCROLLS {
            return None;
        }
        if let Some(last) = levels.last_mut() {
            // Around the outermost one, every clip of the boxes around it.
            last.0 = match f.clip {
                Some(c) => meet(Some(c), f.port),
                None => Some(f.port),
            };
        }
        let mut out: crate::scrollbar::BarScrolls = Default::default();
        for (slot, level) in out.iter_mut().zip(levels.into_iter().rev()) {
            *slot = Some(level);
        }
        Some((out, inner))
    }
}
