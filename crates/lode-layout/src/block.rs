//! Block layout in normal flow (CSS 2.1 §10.3.3 widths, §10.6.3 heights,
//! §8.3.1 margin collapsing).
//!
//! Margin collapsing is implemented for: adjacent siblings; a parent and its
//! first in-flow child when no top border or padding separates them; a parent
//! with `height: auto` and its last in-flow child when no bottom border or
//! padding separates them; and boxes that collapse through (no height, no
//! border/padding, no line boxes, no non-empty children). Positive margins
//! combine by maximum, negative ones by minimum, and the result is their sum.
//! The margins of a box that establishes a block formatting context never collapse with its
//! children's and it is never collapsed through (see [`establishes_bfc`]); the root does too.
//! Simplifications: a box that collapses through is placed at the
//! position its top margin resolves to without its own bottom margin (as if it
//! had a bottom border). `min-height` above zero prevents collapsing through, and
//! a `min-height`/`max-height` that changes an auto height keeps the last child's bottom
//! margin inside the box.
//!
//! Out-of-flow boxes (`position: absolute | fixed`, CSS 2.1 §9.6) are not laid out with their
//! parent's flow. While the in-flow tree is laid out each one is recorded with its static
//! position ([`PendingAbs`]); the nearest ancestor that is positioned (any `position` other than
//! `static`) or has a `transform`, `filter` or `backdrop-filter` (for `fixed` boxes too,
//! CSS Transforms 1 §3, Filter Effects 1 §2, Filter Effects 2 §3) then lays
//! them out against its padding box once its own size
//! is known (§10.1, §10.3.7, §10.6.4; a replaced box takes its width as an inline replaced
//! box does, §10.3.8) and appends them to its `children` (so they paint after the
//! in-flow content and are clipped by that box's `overflow`, as §11.1.1 requires). Boxes nothing
//! claims (and every `fixed` box) are laid out by the caller against the initial containing
//! block. The count of such boxes is capped at [`MAX_ABS_BOXES`].
//!
//! Floating block boxes (`float: left | right`, CSS 2.1 §9.5) are laid out in their parent's
//! flow order but take no space in it: a float is placed at the flow position (the top of the
//! next line box) against the left or right content edge, with its §10.3.5 width (shrink-to-fit
//! when `auto`, auto margins 0), and moved below the floats laid out before it that it does not
//! fit beside. Its margins do not collapse, it does not advance the flow cursor or the parent's
//! height, and it adds nothing to the parent's intrinsic widths. At most [`MAX_FLOATS`] per block
//! formatting context are laid out; further ones stay in flow. A float paints in tree order with
//! the in-flow content and is not a containing block. The floats of a block formatting context
//! live in [`BlockLayout::floats`] (absolute coordinates) and are shared by the in-flow blocks
//! nested in it that do not establish one themselves; [`BlockLayout::layout_block`] swaps in an
//! empty set for a box that does. A box that establishes a block formatting context is as tall as
//! its own floats (CSS 2.1 §10.6.7): an auto height grows to the bottom margin edge of the lowest
//! one, unless it has a definite height or size containment (the floats then overflow it), and
//! `min-height` / `max-height` clamp the grown height (§10.7). Inline layout shortens its lines by
//! the floats (see [`crate::inline`]) and a block that establishes a formatting context is
//! narrowed beside them ([`BlockLayout::avoid_floats`]).
//!
//! `clear` (CSS 2.1 §9.5.2) moves a block-level box down so that its top border edge is
//! below the bottom margin edge of the floats it clears; its own top margin still collapses
//! with the preceding margins above the clearance. A cleared float has its top margin edge
//! below the floats it clears; the floats of the whole block formatting context are considered, the ancestors'
//! included.
//!
//! Boxes that establish a block formatting context (the root, `inline-block` boxes, flex
//! items, table cells, out-of-flow boxes, floats, `overflow` other than `visible`/`clip`, `flow-root`
//! and transformed boxes, see [`Flow`] and [`establishes_bfc`]) and flex containers (see [`crate::flex`]) never collapse margins with
//! their children. An `inline-block` gets its used width from the inline layout
//! (shrink-to-fit, CSS 2.1 §10.3.9) and its auto margins are 0.
//!
//! Tables (see [`crate::table`]) are formatting-context roots too: a block-level `table` gets its
//! width from [`BlockLayout::child_flow`] ([`Flow::Table`], auto margins centre it) and its
//! cells are laid out as [`Flow::Cell`] boxes by the table algorithm.
//!
//! Block-level boxes in normal flow use the effective `justify-self` of CSS Box Alignment 3 §6.1:
//! their own, or the container's `justify-items` when it is `auto`, with `left`, `right`,
//! `self-start` and `self-end` resolved against the item's and container's directions. A
//! non-`stretch` alignment gives an `auto` width the shrink-to-fit size and places the box in
//! the room its margins leave (auto margins take precedence and overflow is allowed unless the
//! alignment is `safe`). Floats and out-of-flow boxes are not aligned.

use lode_css::{
    AlignItems, AnchorScope, BlockSide, BoxSizing, Clear, ComputedStyle, Direction, Display, Float,
    LengthPercentage, LengthPercentageAuto, Overflow, Position, PositionArea, PositionAreaAxis,
    SharedStyle, SizeKeyword, StyledDocument, WritingMode,
};
use lode_dom::{Document, NodeId, NodeMap};
use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::box_gen::{BoxContent, BoxExtra, BoxNode, InlineItem};
use crate::flex::FlexArea;
use crate::inline::{layout_inline, vertical_metrics};
use crate::intrinsic::Intrinsic;
use crate::list::place_marker;
use crate::subtree::Begun;
use crate::table::{TableArea, TableMetrics};
use crate::text_system::{MAX_COORD, TextSystem, finite, non_negative};
use crate::{Dimensions, EdgeSizes, LayoutBox, LineBox, ListMarker, Rect, translate};

/// A set of adjoining margins being collapsed: the largest positive and the
/// most negative margin seen so far.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub(crate) struct CollapsedMargin {
    positive: f32,
    negative: f32,
    /// The largest quirky margin (`ComputedStyle::quirky_margins`; quirks mode only).
    quirky: f32,
    /// At the start of a box where quirky margins do not count.
    quirky_start: bool,
}

impl CollapsedMargin {
    pub(crate) fn parts(self) -> (f32, f32, f32, bool) {
        (self.positive, self.negative, self.quirky, self.quirky_start)
    }
    pub fn new(m: f32) -> Self {
        CollapsedMargin::default().join(m)
    }

    pub fn join(self, m: f32) -> Self {
        CollapsedMargin {
            positive: self.positive.max(m),
            negative: self.negative.min(m),
            ..self
        }
    }

    /// Joins the margin `m`, which is quirky or not.
    fn join_quirky(self, m: f32, quirky: bool) -> Self {
        if quirky {
            CollapsedMargin {
                quirky: self.quirky.max(m),
                ..self
            }
        } else {
            self.join(m)
        }
    }

    fn join_set(self, other: CollapsedMargin) -> Self {
        CollapsedMargin {
            positive: self.positive.max(other.positive),
            negative: self.negative.min(other.negative),
            quirky: self.quirky.max(other.quirky),
            quirky_start: self.quirky_start || other.quirky_start,
        }
    }

    /// The resulting margin.
    pub fn resolve(self) -> f32 {
        if self.quirky_start {
            self.at_quirky_end()
        } else {
            self.positive.max(self.quirky) + self.negative
        }
    }

    /// The resulting margin at the end of a box where quirky margins do not count.
    fn at_quirky_end(self) -> f32 {
        self.positive + self.negative
    }
}

/// The containing block of a box: its content box's x, width and (definite) height, and whether
/// its `direction` is `rtl` (which decides what an over-constrained width gives way, CSS 2.1
/// §10.3.3). Only the block flow sets `rtl`; flex, grid, table and inline-block contexts say
/// `false`, which keeps the left-to-right resolution there.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct ContainingBlock {
    pub x: f32,
    pub width: f32,
    pub height: Option<f32>,
    pub rtl: bool,
    /// The containing block's `justify-items` (CSS Box Alignment 3 §6.1), used by its block
    /// children in normal flow whose `justify-self` is `auto`.
    pub justify_items: AlignItems,
    /// An ancestor asks to trim the block-start edge of the first formatted line in this box's
    /// subtree (see [`crate::block::trim_start`]).
    pub trim_start: bool,
    /// An ancestor asks to trim the block-end edge of the last formatted line in this box's
    /// subtree.
    pub trim_end: bool,
}

/// Most out-of-flow boxes laid out per document; further ones generate no box. Each box is laid
/// out once, so this bounds the work they cause (see docs/SECURITY_MODEL.md).
pub(crate) const MAX_ABS_BOXES: usize = 200_000;

/// Most fallback layouts tried for `position-try-fallbacks` per document (each is one more
/// layout of the positioned box; see docs/SECURITY_MODEL.md). Past it the base layout is used.
pub(crate) const MAX_POSITION_TRY_LAYOUTS: usize = 1024;

/// Anchor search work (boxes indexed and anchor entries examined) per layout pass, so
/// `anchor()` lookups stay bounded on hostile input (see docs/SECURITY_MODEL.md). When it
/// runs out, `anchor()` uses its fallback value.
pub(crate) const MAX_ANCHOR_WORK: usize = 1 << 20;

/// Most element boxes indexed for anchors in one containing block.
const MAX_ANCHOR_BOXES: usize = 16_384;

/// Most anchor elements kept in one containing block's index.
const MAX_ANCHOR_ENTRIES: usize = 1_024;

/// Most boxes in one acceptable-anchor chain (the boxes nested at most `MAX_DEPTH` deep).
const MAX_ANCHOR_CHAIN: usize = 256;

/// Most DOM parent steps walked to find an ancestor anchor or test for an inclusive
/// descendant.
const MAX_ANCHOR_DOM: usize = 1_024;

/// Most floats laid out in one block's flow. A float is placed by scanning those before it that
/// have not ended above it, so the further ones are laid out in flow like a block instead (see
/// docs/SECURITY_MODEL.md).
pub(crate) const MAX_FLOATS: usize = 4096;

/// Most boxes [`BlockLayout::margins_after`] looks at. Past them a float before the first content of
/// its parent is placed by the margins found so far.
const MAX_MARGINS_AHEAD: usize = 64;

/// Most times per layout pass a float that follows text is laid out ahead and the text before
/// it laid out a second time so that the float sits beside the text's last line (see
/// [`BlockLayout::flow_blocks`]); further floats go below that text. What it lays out counts
/// against the work of the flex items too (docs/SECURITY_MODEL.md).
pub(crate) const MAX_FLOAT_RELAYOUTS: usize = 16_384;

/// The margin box of a float laid out in a block formatting context, in absolute px.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FloatRect {
    side: Float,
    x: f32,
    width: f32,
    top: f32,
    bottom: f32,
    /// The float area shape (`shape-outside`), absolute px; `None` is the margin box.
    shape: Option<crate::shape::FloatShape>,
}

/// The exclusion area of a drop cap (`initial-letter`, CSS Inline Layout 3 §7.9): an in-flow
/// initial letter box that shortens the lines it overlaps (and the lines of following blocks, see
/// [`Floats::add_initial`]). It is not a float: `clear` ignores it and it does not grow a block.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct InitialExclusion {
    pub side: Float,
    pub x: f32,
    pub top: f32,
    pub width: f32,
    pub bottom: f32,
}

/// A float among the inline content of a block, laid out before the lines are made (see
/// [`crate::inline`]).
#[derive(Clone, Debug)]
pub(crate) struct LineFloat {
    /// Its index in the `abs` list of the block, which its marker has.
    pub abs: usize,
    pub side: Float,
    pub clear: Clear,
    /// Its margin box.
    pub width: f32,
    pub height: f32,
    pub shape: Option<crate::shape::FloatShape>,
}

/// The floats among the inline content of a block, with what they laid out.
#[derive(Default)]
struct LineFloats<'b> {
    results: Vec<BlockResult<'b>>,
    floats: Vec<LineFloat>,
}

impl FloatRect {
    /// Whether the margin box intersects the vertical extent `y .. y + h` (a zero or tiny `h`
    /// is a point at `y`). A float without height intersects only an extent that has it strictly
    /// inside (it still shortens a line box that straddles it), never a point.
    fn intersects(&self, y: f32, h: f32) -> bool {
        if self.width <= 0.0 {
            // An empty margin box shortens nothing and is not avoided.
            false
        } else if self.bottom > self.top {
            self.bottom > y && self.top < y + h.max(FIT_EPSILON)
        } else {
            self.top > y && self.top < y + h
        }
    }

    /// Whether the float area (the shape when it has one) intersects the vertical extent
    /// `y .. y + h`.
    fn area_intersects(&self, y: f32, h: f32) -> bool {
        match &self.shape {
            Some(s) => s.intersects(y, h),
            None => self.intersects(y, h),
        }
    }

    /// The bottom an in-flow line that does not fit beside the float moves to: the bottom
    /// of the float area shape, or the margin box's bottom.
    fn area_bottom(&self) -> f32 {
        match &self.shape {
            Some(s) => s.bottom(),
            None => self.bottom,
        }
    }
}

/// The floats laid out so far in a block formatting context, in tree order (CSS 2.1 §9.5.1),
/// in absolute coordinates. The boxes of the context that do not establish a block formatting
/// context themselves share it (see [`BlockLayout::floats`]), so a float reaches the lines and
/// blocks that follow it in nested blocks too. A query scans the floats from the first that
/// reaches down to where it looks: a page can have thousands, but few beside one another.
#[derive(Default, Clone, PartialEq)]
pub(crate) struct Floats {
    rects: Vec<FloatRect>,
    /// For each float, how far it and those before it go.
    reach: Vec<Reach>,
    /// Drop cap exclusion areas (CSS Inline Layout 3 §7.9), in document order.
    initials: Vec<FloatRect>,
    /// For each initial exclusion, the lowest bottom of it and those before it: a query starts
    /// at the first one that can still reach down to where it looks.
    initial_reach: Vec<f32>,
}

#[derive(Copy, Clone, Debug, PartialEq)]
struct Reach {
    /// The lowest top.
    top: f32,
    /// The lowest bottom of the left and of the right floats.
    left: f32,
    right: f32,
    /// The lowest bottom of a margin box or of a shape.
    area: f32,
}

impl Reach {
    const NONE: Self = Self {
        top: f32::NEG_INFINITY,
        left: f32::NEG_INFINITY,
        right: f32::NEG_INFINITY,
        area: f32::NEG_INFINITY,
    };
}

impl Floats {
    pub(crate) fn is_empty(&self) -> bool {
        self.rects.is_empty() && self.initials.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.rects.len().saturating_add(self.initials.len())
    }

    fn push(&mut self, f: FloatRect) {
        let mut reach = self.reach();
        reach.top = reach.top.max(f.top);
        reach.area = reach.area.max(f.bottom).max(f.area_bottom());
        match f.side {
            Float::Right => reach.right = reach.right.max(f.bottom),
            _ => reach.left = reach.left.max(f.bottom),
        }
        self.rects.push(f);
        self.reach.push(reach);
    }

    fn reach(&self) -> Reach {
        self.reach.last().copied().unwrap_or(Reach::NONE)
    }

    /// The floats without those at the start that all end above `y`.
    fn from(&self, y: f32) -> &[FloatRect] {
        &self.rects[self.reach.partition_point(|r| r.area < y)..]
    }

    /// The initial letter exclusions without those at the start that all end at or above `y`.
    fn initials_from(&self, y: f32) -> &[FloatRect] {
        &self.initials[self.initial_reach.partition_point(|&b| b <= y)..]
    }

    /// The horizontal range `(left, right)` left for content in the vertical extent
    /// `y .. y + h` of a containing block spanning `left ..= right`: inside the margin boxes of
    /// the left floats and the right floats that intersect the extent (CSS 2.1 §9.5). Never
    /// negative in width (`right >= left`).
    pub(crate) fn range(&self, y: f32, h: f32, left: f32, right: f32) -> (f32, f32) {
        let (mut l, mut r) = (finite(left), finite(right));
        for f in self.from(y) {
            if let Some(shape) = &f.shape {
                if let Some(edge) = shape.edge(f.side, y, h) {
                    match f.side {
                        Float::Right => r = r.min(edge),
                        _ => l = l.max(edge),
                    }
                }
                continue;
            }
            if !f.intersects(y, h) {
                continue;
            }
            match f.side {
                Float::Right => r = r.min(f.x),
                _ => l = l.max(finite(f.x + f.width)),
            }
        }
        for f in self.initials_from(y) {
            if !f.intersects(y, h) {
                continue;
            }
            match f.side {
                Float::Right => r = r.min(f.x),
                _ => l = l.max(finite(f.x + f.width)),
            }
        }
        (l, r.max(l))
    }

    /// The lowest margin edge among the floats nearest below `y` that intersect `y .. y + h`:
    /// where a line that does not fit beside them moves to. Always below `y`.
    pub(crate) fn next_bottom(&self, y: f32, h: f32) -> Option<f32> {
        self.from(y)
            .iter()
            .filter(|f| f.area_intersects(y, h))
            .map(|f| f.area_bottom())
            .chain(
                self.initials_from(y)
                    .iter()
                    .filter(|f| f.intersects(y, h))
                    .map(|f| f.bottom),
            )
            .reduce(f32::min)
    }

    /// Adds the exclusion area of a drop cap (`initial-letter`, CSS Inline Layout 3 §7.9): its
    /// box starts at `x`, `top`, is `width` wide and ends at `bottom`, on `side` (the line's
    /// start side). It shortens the lines that overlap it, in this inline formatting context and
    /// in the following blocks of the block formatting context, and counts towards [`MAX_FLOATS`].
    /// Returns false when the list is full (the cap then excludes nothing).
    pub(crate) fn add_initial(&mut self, e: InitialExclusion) -> bool {
        if self.len() >= MAX_FLOATS {
            return false;
        }
        let top = finite(e.top);
        let bottom = finite(e.bottom).max(top);
        let f = FloatRect {
            side: match e.side {
                Float::Right => Float::Right,
                _ => Float::Left,
            },
            x: finite(e.x),
            width: non_negative(finite(e.width)),
            top,
            bottom,
            shape: None,
        };
        let reach = self
            .initial_reach
            .last()
            .copied()
            .unwrap_or(f32::NEG_INFINITY)
            .max(bottom);
        self.initials.push(f);
        self.initial_reach.push(reach);
        true
    }

    /// Where an initial letter box `width` wide and `height` high, normally at `x` (the line's
    /// start edge) with its top at `top`, goes so that it does not overlap the margin boxes of
    /// floats of this formatting context (CSS Inline Layout 3 §7.9.3): shifted inward past a
    /// float on its own side, or down below an overlapping float (or a previous initial letter),
    /// until it fits or there are no more floats. Returns its final `(x, top)`.
    pub(crate) fn place_initial(
        &self,
        side: Float,
        x: f32,
        top: f32,
        width: f32,
        height: f32,
    ) -> (f32, f32) {
        const EPS: f32 = 1e-3;
        let w = non_negative(finite(width));
        let h = non_negative(finite(height));
        let default_x = finite(x);
        let (mut x, mut top) = (default_x, finite(top));
        if w <= 0.0 {
            return (x, top);
        }
        let overlaps = |f: &FloatRect, x: f32, top: f32| {
            f.width > 0.0
                && x < finite(f.x + f.width) - EPS
                && x + w > f.x + EPS
                && f.bottom > top + EPS
                && f.top < top + h - EPS
        };
        // Each inward shift passes a float on the same side and each move down passes at least
        // one float, so a bounded number of steps reaches the result.
        let budget = self.len().saturating_mul(2).saturating_add(2);
        for _ in 0..=budget {
            let mut inward = 0.0f32;
            let mut down: Option<f32> = None;
            let mut blocked = false;
            let mut consider = |f: &FloatRect, initial: bool| {
                if !overlaps(f, x, top) {
                    return;
                }
                if !initial && f.side == side {
                    match side {
                        Float::Right => inward = inward.min(finite(f.x - w - x)),
                        _ => inward = inward.max(finite(f.x + f.width - x)),
                    }
                } else {
                    // A float on the other side cannot be passed by shifting inward, and a
                    // previous initial letter must be cleared (CSS Inline Layout 3 §7.9.2).
                    blocked = true;
                    let b = finite(f.bottom);
                    if b > top {
                        down = Some(down.map_or(b, |d: f32| d.min(b)));
                    }
                }
            };
            for f in self.from(top) {
                consider(f, false);
            }
            for f in self.initials_from(top) {
                consider(f, true);
            }
            if !blocked && inward == 0.0 {
                return (x, top);
            }
            let next_x = finite(x + inward);
            if !blocked && next_x != x && (next_x - x).abs() > EPS {
                x = next_x;
                continue;
            }
            let Some(b) = down else {
                // Only same-side floats overlap and shifting inward would not move the box.
                if next_x != x && (next_x - x).abs() > EPS {
                    x = next_x;
                    continue;
                }
                return (x, top);
            };
            top = b;
            x = default_x;
        }
        (x, top)
    }

    /// The bottom margin edge of the lowest float: the height a block formatting context grows
    /// to include (CSS 2.1 §10.6.7). `None` without floats.
    pub(crate) fn lowest_bottom(&self) -> Option<f32> {
        let reach = self.reach.last()?;
        Some(reach.left.max(reach.right))
    }

    /// Places a `side` float with a `w` x `h` margin box at the flow position `y` (the top of
    /// the next line box) against the left or right edge of the containing block spanning
    /// `cb_x ..= cb_x + cbw`, below the floats it does not fit beside (CSS 2.1 §9.5.1). Returns
    /// the absolute x and y of its margin box. Its top is never above an earlier float's top
    /// (rule 5).
    ///
    /// Each move down skips at least one float, so the loop runs at most once per float laid
    /// out so far. A float wider than the space beside the floats is placed at its edge and
    /// overflows (CSS 2.1: "it is shifted downward until either it fits or there are no more
    /// floats present").
    fn place(
        &mut self,
        side: Float,
        (w, h): (f32, f32),
        y: f32,
        (cb_x, cbw): (f32, f32),
        shape: Option<crate::shape::FloatShape>,
    ) -> (f32, f32) {
        // The caller resolves the logical keywords; only the two physical sides are recorded.
        let side = match side {
            Float::Right | Float::InlineEnd => Float::Right,
            _ => Float::Left,
        };
        // Negative margins may leave a margin box of less than nothing: it takes no room, but its
        // right edge still goes to the edge of the containing block.
        let (w, h) = (finite(w), non_negative(h));
        // Rule 5: not above the top of an earlier float (every float of the context precedes
        // this one in the source).
        let mut top = finite(y).max(self.reach().top);
        for _ in 0..=self.rects.len() {
            let mut left = finite(cb_x);
            let mut right = finite(cb_x + cbw);
            // The edges of the floats beside it, which may lie outside the containing block.
            let (mut left_f, mut right_f): (Option<f32>, Option<f32>) = (None, None);
            let mut lowest: Option<f32> = None;
            let mut scan = |f: &FloatRect| {
                // A float without height still sits beside the floats that cover its top edge.
                // A shape can shorten a line but the float's margin box still places others.
                if f.bottom <= top || (f.top > top && f.top >= top + h) {
                    return;
                }
                // It may fit once the shortest of them has ended.
                lowest = Some(lowest.map_or(f.bottom, |b: f32| b.min(f.bottom)));
                match f.side {
                    Float::Right => {
                        right = right.min(f.x);
                        right_f = Some(right_f.map_or(f.x, |r: f32| r.min(f.x)));
                    }
                    _ => {
                        let edge = finite(f.x + f.width);
                        left = left.max(edge);
                        left_f = Some(left_f.map_or(edge, |l: f32| l.max(edge)));
                    }
                }
            };
            for f in self.from(top) {
                scan(f);
            }
            for f in self.initials_from(top) {
                scan(f);
            }
            // A float wider than its containing block may stick out of it on the side of the
            // opposite floats (rule 3): it is only kept off the floats themselves.
            match side {
                Float::Right => left = left_f.unwrap_or(left),
                _ => right = right_f.unwrap_or(right),
            }
            let Some(bottom) = lowest else {
                // Nothing beside it: it goes against its edge, overflowing if it is wider.
                return self.record(side, w, h, top, (cb_x, cbw), shape);
            };
            if w <= right - left + FIT_EPSILON {
                let x = match side {
                    Float::Right => finite(right - w),
                    _ => left,
                };
                return self.record_at(side, x, w, h, top, shape);
            }
            if bottom <= top {
                break;
            }
            top = bottom;
        }
        // No room beside the floats: it overflows on its side.
        self.record(side, w, h, top, (cb_x, cbw), shape)
    }

    /// Places the float `f` of a line at `y` or below, in a containing block spanning `cb` (see
    /// [`Self::place`]), and returns what was recorded.
    pub(crate) fn place_in_line(&mut self, f: &LineFloat, y: f32, cb: (f32, f32)) -> FloatRect {
        let y = finite(y + self.clearance(f.clear, y));
        let size = (f.width, f.height);
        if self.len() >= MAX_FLOATS {
            // Past the cap it takes its place and shortens nothing.
            let mut alone = Floats::default();
            alone.place(f.side, size, y, cb, None);
            return alone.rects.remove(0);
        }
        self.place(f.side, size, y, cb, f.shape.clone());
        self.rects[self.rects.len() - 1].clone()
    }

    /// Whether the float `f` would go below `y` whatever its width: below the floats it clears, or
    /// level with an earlier float that is lower (CSS 2.1 §9.5.1, rule 5).
    pub(crate) fn pushes_down(&self, f: &LineFloat, y: f32) -> bool {
        self.clearance(f.clear, y) > 0.0 || self.reach().top > y
    }

    /// Records a float placed in a line (see [`Self::place_in_line`]).
    fn add(&mut self, f: FloatRect) {
        if self.rects.len() < MAX_FLOATS {
            self.push(f);
        }
    }

    /// Records a float of margin box width `w` and height `h` at y `top`, against its edge.
    fn record(
        &mut self,
        side: Float,
        w: f32,
        h: f32,
        top: f32,
        (cb_x, cbw): (f32, f32),
        shape: Option<crate::shape::FloatShape>,
    ) -> (f32, f32) {
        let x = match side {
            Float::Right => finite(finite(cb_x + cbw) - w),
            _ => finite(cb_x),
        };
        self.record_at(side, x, w, h, top, shape)
    }

    /// Records a float of margin box width `w` and height `h` at `x` and `top`. A`Shape` is
    /// relative to the margin box's top-left corner; it is moved to its absolute position.
    fn record_at(
        &mut self,
        side: Float,
        x: f32,
        w: f32,
        h: f32,
        top: f32,
        mut shape: Option<crate::shape::FloatShape>,
    ) -> (f32, f32) {
        if let Some(s) = &mut shape {
            s.shift(finite(x), finite(top));
        }
        self.push(FloatRect {
            side,
            x,
            width: non_negative(w),
            top,
            bottom: finite(top + h),
            shape,
        });
        (x, top)
    }

    /// The clearance a block-level box with `clear` whose hypothetical top border edge is at
    /// `border_edge` needs so that its top border edge is below the floats it clears (CSS 2.1
    /// §9.5.2), or 0 when it is already past them. Only the floats on the cleared side,
    /// laid out before the box, are considered.
    ///
    /// The box only moves when the hypothetical position is not past a relevant float; the
    /// amount then places its border edge at the bottom of the lowest such float, and its own
    /// top margin still collapses with the preceding margins above the clearance.
    pub(crate) fn clearance(&self, clear: Clear, border_edge: f32) -> f32 {
        let border_edge = finite(border_edge);
        let Reach { left, right, .. } = self.reach();
        let lowest = match clear {
            Clear::None => border_edge,
            Clear::Left | Clear::InlineStart => border_edge.max(left),
            Clear::Right | Clear::InlineEnd => border_edge.max(right),
            Clear::Both => border_edge.max(left).max(right),
        };
        non_negative(finite(lowest - border_edge))
    }
}

/// `clear` with its logical sides mapped to physical ones, as [`float_side`].
pub(crate) fn clear_side(c: Clear, rtl: bool) -> Clear {
    match (c, rtl) {
        (Clear::InlineStart, false) | (Clear::InlineEnd, true) => Clear::Left,
        (Clear::InlineStart, true) | (Clear::InlineEnd, false) => Clear::Right,
        _ => c,
    }
}

/// The used physical side of `float` in a containing block whose `direction` is rtl or not
/// (CSS Logical Properties 1 §2.2: the mapping uses the writing mode and direction of the
/// containing block; `inline-start` is the line-left side, `left` in `ltr` and `right` in `rtl`,
/// and `inline-end` the line-right side). The physical keywords stay as they are; the sides a
/// [`FloatRect`] records are always `Left` or `Right`.
pub(crate) fn float_side(f: Float, rtl: bool) -> Float {
    match f {
        Float::InlineStart => {
            if rtl {
                Float::Right
            } else {
                Float::Left
            }
        }
        Float::InlineEnd => {
            if rtl {
                Float::Left
            } else {
                Float::Right
            }
        }
        other => other,
    }
}

/// Tolerance when testing whether a float fits beside the floats laid out so far.
pub(crate) const FIT_EPSILON: f32 = 1e-3;

/// An out-of-flow box waiting for its containing block, with its static position (the margin
/// box's top-left corner where it would have been in flow, absolute px).
pub(crate) struct PendingAbs<'b> {
    node: &'b BoxNode,
    x: f32,
    y: f32,
    /// A grid container's own out-of-flow child: the grid area edges (left, right, top, bottom,
    /// absolute px; `None`: the edge of the padding box) that replace those of the containing
    /// block when the grid container is it (CSS Grid 1 §9.2).
    area: [Option<f32>; 4],
    /// The box is aligned in a rectangle instead of placed at (`x`, `y`) (a flex or grid
    /// container's out-of-flow child, see [`StaticAlign`]).
    align: Option<StaticAlign>,
}

/// The static position of an out-of-flow child of a flex container (CSS Flexbox 1 §4.1: placed as
/// the sole flex item of the container's content box `rect`, aligned by `justify-content` and
/// `align-self`) or of a grid container (CSS Grid 1 §9.2: aligned in the content box by
/// `justify-self` and `align-self`). `x` and `y` are the fractions of the free space (in the
/// horizontal and vertical axis) before the box: 0 the left / top edge, 0.5 centre, 1 the
/// right / bottom edge.
#[derive(Copy, Clone, Debug)]
pub(crate) struct StaticAlign {
    pub rect: Rect,
    pub x: f32,
    pub y: f32,
}

impl StaticAlign {
    /// The fraction of the free space before a box that `align` places in one axis of a
    /// static position rectangle: 0 start, 0.5 centre, 1 end (`normal`, `stretch` and
    /// `baseline` act as `start`; `flow-start` / `flow-end` are resolved before this, so
    /// they act as `start` / `end`).
    pub(crate) fn fraction(align: lode_css::AlignItems) -> f32 {
        use lode_css::AlignItems as A;
        match align {
            A::AnchorCenter | A::Center | A::SafeCenter => 0.5,
            A::SafeEnd
            | A::SafeFlexEnd
            | A::End
            | A::FlexEnd
            | A::FlowEnd
            | A::SelfEnd
            | A::Right => 1.0,
            A::Stretch
            | A::FlexStart
            | A::Start
            | A::Baseline
            | A::LastBaseline
            | A::FlowStart
            | A::SelfStart
            | A::Left => 0.0,
        }
    }
}

impl<'b> PendingAbs<'b> {
    /// An out-of-flow box whose static position is (`x`, `y`).
    pub(crate) fn new(node: &'b BoxNode, x: f32, y: f32) -> Self {
        PendingAbs {
            node,
            x,
            y,
            area: [None; 4],
            align: None,
        }
    }

    pub(crate) fn node(&self) -> &'b BoxNode {
        self.node
    }

    /// Aligns the box in `align` instead of placing it at its static position.
    pub(crate) fn aligned(&mut self, align: StaticAlign) {
        self.align = Some(align);
    }

    /// Sets the grid area edges of the containing block (see the field).
    pub(crate) fn set_area(&mut self, area: [Option<f32>; 4]) {
        self.area = area;
    }
}

impl PendingAbs<'_> {
    /// Moves the static position (the box it belongs to was moved).
    pub(crate) fn shift(&mut self, dx: f32, dy: f32) {
        self.x = finite(self.x + dx);
        self.y = finite(self.y + dy);
        if let Some(a) = &mut self.align {
            a.rect.x = finite(a.rect.x + dx);
            a.rect.y = finite(a.rect.y + dy);
        }
    }
}

/// What places an out-of-flow box vertically once its height is known (CSS 2.1 §10.6.4).
#[derive(Copy, Clone, Debug)]
pub(crate) struct AbsVertical {
    top: Option<f32>,
    bottom: Option<f32>,
    cb_y: f32,
    cb_height: f32,
    /// Used top and bottom margins; zero for one that is still `auto`.
    margins: (f32, f32),
    /// Between two offsets the `auto` ones of the margins take what the height leaves: `true`
    /// for each of them when the height is only known after the layout.
    auto_margins: Option<(bool, bool)>,
    /// Vertical padding and borders.
    vedges: f32,
    align: Option<StaticAlign>,
    /// The `position-area` alignment of the box, if any (CSS Anchor Positioning 1 §4.1).
    area: Option<AreaAlign>,
    /// The static position's top (absolute px).
    static_y: f32,
}

impl AbsVertical {
    /// The used margins of a box between two offsets whose height without them leaves `free`
    /// (`None`: an `auto` margin).
    fn solve_margins(free: f32, mt: Option<f32>, mb: Option<f32>) -> (f32, f32) {
        match (mt, mb) {
            (None, None) => (free / 2.0, free / 2.0),
            (None, Some(mb)) => (free - mb, mb),
            (Some(mt), None) => (mt, free - mt),
            (Some(mt), Some(mb)) => (mt, mb),
        }
    }

    /// Top of the margin box, relative to the containing block's top padding edge, for a
    /// content height `h`.
    fn margin_top(&self, h: f32) -> f32 {
        let (mt, mb) = self.margins;
        let outer = mt + self.vedges + h + mb;
        if let Some(a) = self.area {
            return match a {
                AreaAlign::Fraction(f) => {
                    let (t, b) = (self.top.unwrap_or(0.0), self.bottom.unwrap_or(0.0));
                    let free = self.cb_height - t - b - outer;
                    finite(t + f * free)
                }
                AreaAlign::AnchorCenter(y) => finite(y - self.cb_y - outer / 2.0),
                AreaAlign::Stretch => finite(self.top.unwrap_or(0.0)),
            };
        }
        match (self.top, self.bottom) {
            (Some(t), _) => t,
            (None, Some(bt)) => self.cb_height - bt - outer,
            (None, None) => match self.align {
                Some(a) => finite(a.rect.y - self.cb_y + a.y * (a.rect.height - outer)),
                None => finite(self.static_y - self.cb_y),
            },
        }
    }
}

/// The solved geometry of an out-of-flow box (CSS 2.1 §10.3.7, §10.6.4).
#[derive(Copy, Clone, Debug)]
pub(crate) struct AbsFlow {
    /// Left edge of the margin box.
    x: f32,
    width: f32,
    margin_h: (f32, f32),
    margin_v: (f32, f32),
    /// Used content height when it does not depend on the content (clamped).
    height: Option<f32>,
}

impl AbsFlow {
    pub(crate) fn floats(&self) -> [f32; 6] {
        let ((l, r), (t, b)) = (self.margin_h, self.margin_v);
        [self.x, self.width, l, r, t, b]
    }
    pub(crate) fn height(&self) -> Option<f32> {
        self.height
    }
}

/// Where an in-flow child goes in [`BlockLayout::flow_blocks_range`] (see
/// [`BlockLayout::place_child`]): kept small, it is on the stack once per nesting level.
#[derive(Copy, Clone, Debug)]
struct ChildPlace {
    cb: ContainingBlock,
    clearance: f32,
    /// The box has clearance, which can be negative (see [`clears_before`]).
    cleared: bool,
    /// The clearance before the box avoided floats.
    clear0: f32,
    hypothetical: f32,
    avoiding: bool,
    y: f32,
    incoming: CollapsedMargin,
    flow: Flow,
    adjoin: Adjoin,
}

/// How a box takes part in layout.
#[derive(Copy, Clone, Debug)]
pub(crate) enum Flow {
    /// A block-level box in normal flow.
    Normal,
    /// The root box; it establishes a block formatting context.
    Root,
    /// An `inline-block` box with its used content width already decided; it
    /// establishes a block formatting context and its auto margins are 0.
    /// `claims`: it is the containing block of every absolute box in it, positioned or not (its
    /// caller has nowhere to pass them on to).
    Atomic { width: f32, claims: bool },
    /// A flex item laid out by [`crate::flex`]: like `Atomic` (a formatting context root with
    /// auto margins 0, which the flex algorithm resolves itself), and `height`, when set, is the
    /// used content height (the main size or the stretched cross size decided by the flex
    /// algorithm; `min-height` / `max-height` were applied there). `content`: the box is laid out
    /// to learn the height of its content, so its own `height`, `min-height` and `max-height`
    /// count as `auto`, 0 and `none`.
    Flex {
        width: f32,
        height: Option<f32>,
        content: bool,
    },
    /// An out-of-flow box with its geometry decided; it establishes a block formatting context.
    Abs(AbsFlow),
    /// A floating box with its used content width (CSS 2.1 §10.3.5: shrink-to-fit, auto
    /// margins 0). It establishes a block formatting context, its margins never collapse and it
    /// takes no space in the flow.
    Float { width: f32 },
    /// A block-level table with its used content width decided by [`crate::table`]; auto margins
    /// centre it (§10.3.3 with that width).
    Table { width: f32 },
    /// A table cell: `width` is the used border-box width (the column width); margins are 0.
    /// `base`, once the rows have their heights, is the content height that percentage heights
    /// in the cell are of; the cell itself stays as tall as its content.
    Cell { width: f32, base: Option<f32> },
}

/// The box model of one block, resolved before its content is laid out.
#[derive(Clone)]
struct Geometry {
    h: Horizontal,
    pt: f32,
    pb: f32,
    bt: f32,
    bb: f32,
    mt: f32,
    mb: f32,
    min_h: f32,
    max_h: Option<f32>,
    /// The block-axis intrinsic keywords of `height`, `min-height` and `max-height`, applied
    /// to the used height once the content's block size is known (see
    /// [`Geometry::keyword_height`]); ignored unless `keyword_block`.
    height_kw: SizeKeyword,
    min_h_kw: SizeKeyword,
    max_h_kw: SizeKeyword,
    /// The block flow decides this box's block size, so the keywords above apply (not a
    /// flex or grid item, a table box or cell, or a replaced box).
    keyword_block: bool,
    /// The containing block's height, for `calc-size()` bases, percentages and `stretch`.
    cb_height: Option<f32>,
    /// The margins `stretch` subtracts (adjoining ones count 0).
    stretch_margins: f32,
    box_sizing: BoxSizing,
    /// The used content height when it is definite.
    specified_height: Option<f32>,
    is_flex: bool,
    is_grid: bool,
    /// A table box: its `height` is a minimum applied by the table module (CSS 2.1 §17.5.3).
    is_table: bool,
    table_height: Option<f32>,
    /// `specified_height` came from `aspect-ratio` and `min-height: auto` is the automatic
    /// minimum size: the box grows to fit its content (see [`ratio_grown_height`]).
    ratio_grow: bool,
    separated_top: bool,
    separated_bottom: bool,
    /// The `body` that fills the root element in quirks mode ([`BlockLayout::fill_body`]).
    fills: bool,
    /// The box establishes a block formatting context: it has floats of its own and its
    /// content does not see those of the surrounding context.
    bfc: bool,
    /// Whether this box is the containing block of the out-of-flow boxes inside it.
    claims: bool,
    /// A transformed or filtered box is also the containing block of `fixed` descendants
    /// (CSS Transforms 1 §3, Filter Effects 1 §2).
    takes_fixed: bool,
    /// Trim the block-start edge of the first formatted line (`text-box-trim` on this box or
    /// requested by an ancestor, see [`ContainingBlock::trim_start`]).
    trim_start: bool,
    /// Trim the block-end edge of the last formatted line.
    trim_end: bool,
}

impl Geometry {
    /// `h` clamped by `min-height` / `max-height`.
    fn clamp_h(&self, h: f32) -> f32 {
        let h = self.max_h.map_or(h, |m| h.min(m));
        finite(h.max(self.min_h))
    }

    /// Whether a block-axis intrinsic keyword applies to this box's used height (see
    /// [`Geometry::keyword_height`]).
    fn has_intrinsic_height(&self) -> bool {
        self.keyword_block
            && (self.height_kw.is_intrinsic()
                || self.min_h_kw.is_intrinsic()
                || self.max_h_kw.is_intrinsic())
    }

    /// The used content height of a box with a preferred `height` of `height`, once its
    /// block-axis intrinsic keywords apply: `content` is the content's block size, which is the
    /// `fit-content` block size of a block container (its min-content block size is its
    /// max-content block size, CSS Box Sizing 3 §3.2), and therefore also what `min-content`
    /// and `max-content` give there. `max-height` caps the preferred size and then
    /// `min-height` floors it (CSS 2.1 §10.7). A `calc-size()` uses `content` as the
    /// `auto`, `min-content`, `max-content` and `fit-content` basis (and the stretch-fit size,
    /// minus margins and edges, for `stretch`), then evaluates its calculation.
    fn keyword_height(&self, height: f32, content: f32) -> f32 {
        if !self.has_intrinsic_height() {
            return height;
        }
        let content = finite(content);
        let mut h = match &self.height_kw {
            SizeKeyword::CalcSize(c) => self
                .calc_size_height(c, content)
                .map_or_else(|| self.clamp_h(content), |v| self.clamp_h(v)),
            kw if kw.is_intrinsic() => self.clamp_h(content),
            _ => height,
        };
        // The maximum applies first and then the minimum, which wins when the two conflict.
        h = match &self.max_h_kw {
            SizeKeyword::CalcSize(c) => match self.calc_size_height(c, content) {
                Some(v) => h.min(v),
                None => h,
            },
            kw if kw.is_intrinsic() => h.min(content),
            _ => self.max_h.map_or(h, |m| h.min(m)),
        };
        h = match &self.min_h_kw {
            SizeKeyword::CalcSize(c) => match self.calc_size_height(c, content) {
                Some(v) => h.max(v),
                None => h.max(self.min_h),
            },
            kw if kw.is_intrinsic() => h.max(content),
            _ => h.max(self.min_h),
        };
        non_negative(h)
    }

    /// The content-box height of a `stretch` basis in the block axis.
    fn stretch_height(&self) -> Option<f32> {
        let base = self.cb_height?;
        let vedges = self.pt + self.pb + self.bt + self.bb;
        Some(non_negative(finite(base - self.stretch_margins - vedges)))
    }

    /// The basis of a `calc-size()` on the block axis, in content-box px; `content` is the
    /// content's block size.
    fn calc_size_basis_height(&self, b: &lode_css::CalcSizeBasis, content: f32) -> f32 {
        match b {
            lode_css::CalcSizeBasis::Auto
            | lode_css::CalcSizeBasis::MinContent
            | lode_css::CalcSizeBasis::MaxContent
            | lode_css::CalcSizeBasis::FitContent => content,
            lode_css::CalcSizeBasis::Stretch => self.stretch_height().unwrap_or(content),
            // `any` is a definite size: the calculation cannot use `size`.
            lode_css::CalcSizeBasis::Any => 0.0,
            lode_css::CalcSizeBasis::Length(l) => {
                let vedges = self.pt + self.pb + self.bt + self.bb;
                content_size(&lp_to_lpa(l), self.cb_height, vedges, self.box_sizing)
                    .unwrap_or(content)
            }
            lode_css::CalcSizeBasis::CalcSize(inner) => {
                self.calc_size_height(inner, content).unwrap_or(content)
            }
        }
    }

    /// The content-box height a `calc-size()` gives on the block axis; `None` when a
    /// percentage in its calculation needs an indefinite containing block height.
    fn calc_size_height(&self, c: &lode_css::CalcSize, content: f32) -> Option<f32> {
        let basis = self.calc_size_basis_height(&c.basis, content);
        let v = c.resolve(self.cb_height, basis)?;
        Some(non_negative(finite(v)))
    }
}

/// The labels a drop-down makes room for, those of a group being indented: of its first 2000
/// options.
fn menu_items(doc: &Document, select: NodeId) -> impl Iterator<Item = String> + '_ {
    lode_dom::forms::options(doc, select)
        .into_iter()
        .take(2000)
        .map(move |o| {
            let mut label = lode_dom::forms::option_label(doc, o);
            if doc.dom_parent(o) != Some(select) {
                label.insert_str(0, "    ");
            }
            label
        })
}

/// A number that stands for [`menu_items`].
pub(crate) fn menu_labels(doc: &Document, select: NodeId) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    menu_items(doc, select).for_each(|label| label.hash(&mut h));
    h.finish()
}

/// Which axes have size containment (CSS Containment 2 §3): `(inline, block)`. A box whose
/// contents are skipped (`content-visibility: hidden`) has both; otherwise this is
/// [`ComputedStyle::has_size_containment`], so `container-type: size` and `contain: size` have
/// both axes, `inline-size` the inline axis only (writing mode is horizontal-tb, so the inline
/// axis is the width), and non-atomic inline and internal table/ruby boxes are excluded.
pub(crate) fn size_containment(style: &ComputedStyle) -> (bool, bool) {
    if style.content_visibility == lode_css::ContentVisibility::Hidden {
        return (true, true);
    }
    style.has_size_containment()
}

/// Whether the style alone makes a block box establish a new block formatting context (CSS 2.1
/// §9.4.1, CSS Display 3 §2.7): `display: flow-root`, `overflow` other than `visible` and `clip`
/// on either axis, and `float` other than `none`. The other roots follow from how the box takes
/// part in layout (see [`Flow`]: the root, `inline-block`, flex items, out-of-flow boxes, floats,
/// table cells) or its `display` (flex and table containers). `transform` and `filter` make a
/// stacking context and a containing block but not a BFC, so margins still collapse through
/// them. Size query containers and layout containment establish independent contexts.
pub(crate) fn establishes_bfc(style: &ComputedStyle) -> bool {
    let scrolls = |o| !matches!(o, Overflow::Visible | Overflow::Clip);
    matches!(style.display, Display::FlowRoot | Display::FlowRootListItem)
        || style.float != Float::None
        || style.has_layout_containment()
        || style.container_type.has_size_query()
        || style.content_visibility != lode_css::ContentVisibility::Visible
        || scrolls(style.overflow_x)
        || scrolls(style.overflow_y)
        || style.is_multicol()
        || style.align_content != lode_css::AlignContent::Stretch
}

/// Whether the children of a box with this style stack up as blocks do, with margins that collapse.
pub(crate) fn holds_blocks(style: &ComputedStyle) -> bool {
    matches!(
        style.display,
        Display::Block
            | Display::ListItem
            | Display::FlowRoot
            | Display::FlowRootListItem
            | Display::InlineBlock
            | Display::TableCell
    ) && !style.is_multicol()
}

/// The margins below the last content of the laid-out block container `b`, which does not let
/// them out: those of its last in-flow blocks, and of the last boxes in these, that collapse (CSS
/// 2.1 §8.3.1). Also the child they come after: `None` when no child has any height.
pub(crate) fn end_margins(b: &crate::LayoutBox) -> (CollapsedMargin, Option<&crate::LayoutBox>) {
    let mut set = CollapsedMargin::default();
    let mut after = None;
    let mut list = &b.children;
    loop {
        let last = list
            .iter()
            .rev()
            .filter(|c| c.style.float == Float::None && !crate::box_gen::is_out_of_flow(&c.style))
            .find(|c| {
                set = set.join(c.dimensions.margin.bottom);
                let through = c.dimensions.border_box().height <= 0. && !establishes_bfc(&c.style);
                if through {
                    set = set.join(c.dimensions.margin.top);
                }
                !through
            });
        after = after.or(last);
        let Some(b) = last else { break };
        let (d, s) = (&b.dimensions, &b.style);
        let open = matches!(s.display, Display::Block | Display::ListItem)
            && !establishes_bfc(s)
            && matches!(s.height, LengthPercentageAuto::Auto)
            && d.border.bottom == 0.
            && d.padding.bottom == 0.;
        if !open {
            break;
        }
        list = &b.children;
    }
    (set, after)
}

/// Whether a block's block-start / block-end margin would be adjoining to its parent's if the
/// parent's sizing properties all had their initial values (CSS Box Sizing 4 §4.2): the
/// stretch-fit size treats such a margin as zero.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub(crate) struct Adjoin {
    pub top: bool,
    pub bottom: bool,
}

#[inline(never)]
fn geometry(
    style: &ComputedStyle,
    cb: ContainingBlock,
    flow: Flow,
    (intr, fits): (Option<Intrinsic>, bool),
    adjoin: Adjoin,
    replaced: bool,
) -> Geometry {
    let is_root = !matches!(flow, Flow::Normal);
    let mut h = horizontal(style, cb, flow, (intr, fits));
    // `scrollbar-gutter: stable` on a scroll container: the gutter is reserved inside the
    // content box (the box's border and padding boxes keep their size; the content width
    // shrinks by the gutter and the padding on those edges grows by it).
    let (gl, gr) = crate::scroll::container_gutter(style);
    if gl > 0.0 || gr > 0.0 {
        let left = gl.min(non_negative(h.width));
        let right = gr.min(non_negative(finite(h.width - left)));
        h.content_x = finite(h.content_x + left);
        h.width = non_negative(finite(h.width - left - right));
        h.padding.0 = finite(h.padding.0 + left);
        h.padding.1 = finite(h.padding.1 + right);
    }
    let cbw = cb.width;
    let pt = resolve_lp(&style.padding.top, cbw);
    let pb = resolve_lp(&style.padding.bottom, cbw);
    let bt = non_negative(style.border_width.top);
    let bb = non_negative(style.border_width.bottom);
    let (mt, mb) = match flow {
        Flow::Abs(a) => a.margin_v,
        Flow::Cell { .. } => (0.0, 0.0),
        _ => (
            resolve_margin(&style.margin.top, cbw).unwrap_or(0.0),
            resolve_margin(&style.margin.bottom, cbw).unwrap_or(0.0),
        ),
    };
    let vedges = pt + pb + bt + bb;
    let hsize = |v: &LengthPercentageAuto| content_size(v, cb.height, vedges, style.box_sizing);
    // `stretch` / `stretch()` on the block axis (CSS Box Sizing 3 §3.2, 4 §4.2): the stretch-fit
    // inner size is the argument (or the containing block's height) minus the margins, border and
    // padding, floored at zero. A margin that would be adjoining to the parent's (see [`Adjoin`])
    // is treated as zero. An indefinite containing block height leaves the property `auto`. Only
    // a box whose block-axis size the block flow decides (one in normal flow, the root, a float, an
    // inline-block or a block-level table) uses it: flex, grid and table cells treat it as
    // `auto` / `0` / `none` (their own algorithm decides the size), and out-of-flow boxes resolve
    // it in the absolute-positioning algorithm (see [`BlockLayout::abs_geometry`]).
    let block_flow = matches!(
        flow,
        Flow::Normal | Flow::Root | Flow::Float { .. } | Flow::Table { .. } | Flow::Atomic { .. }
    );
    // A table wrapper's block margins are not treated as adjoining to the parent's: the
    // stretch-fit size of a table subtracts its margins even as a last child
    // (`stretch-function-table-percentage-001`). Other boxes follow the CSS Box Sizing 4 §4.2
    // collapsing-margin rule.
    let table_margins = style.display.is_table();
    let smt = if adjoin.top && !table_margins {
        0.0
    } else {
        mt
    };
    let smb = if adjoin.bottom && !table_margins {
        0.0
    } else {
        mb
    };
    let stretch = |kw: &SizeKeyword| -> Option<f32> {
        if !block_flow {
            return None;
        }
        let base = match *kw {
            SizeKeyword::Stretch => cb.height?,
            SizeKeyword::StretchLp(ref l) => {
                content_size(&lp_to_lpa(l), cb.height, 0.0, BoxSizing::ContentBox)?
            }
            _ => return None,
        };
        Some(non_negative(base - smt - smb - vedges))
    };
    let k = &style.size_keywords;
    // min/max-height (§10.7): a percentage of an indefinite height is none / 0.
    let min_h = stretch(&k.min_height).unwrap_or_else(|| {
        content_min_size(&style.min_height, cb.height, vedges, style.box_sizing).unwrap_or(0.0)
    });
    let max_h = stretch(&k.max_height).or_else(|| hsize(&style.max_height));
    let content_only = matches!(flow, Flow::Flex { content: true, .. });
    let (min_h, max_h) = if content_only {
        (0.0, None)
    } else {
        (min_h, max_h)
    };
    let hsize = |v: &LengthPercentageAuto| {
        if content_only {
            None
        } else {
            stretch(&k.height).or_else(|| hsize(v))
        }
    };
    let is_flex = matches!(style.display, Display::Flex | Display::InlineFlex);
    let is_grid = style.is_grid_layout();
    let is_table = style.display.is_table();
    // `text-box-trim` applies to ordinary block containers (CSS Inline Layout 3 §6.2: not to
    // multi-column containers, and it does not apply to or propagate through flex, grid or
    // table formatting contexts; vertical writing modes are not supported). An ancestor's trim
    // is blocked by this box's own padding or border on that edge (intervening space).
    let trimmable = !matches!(
        flow,
        Flow::Flex { .. } | Flow::Cell { .. } | Flow::Table { .. }
    ) && !is_flex
        && !is_grid
        && !is_table
        && !style.is_multicol()
        && !style.writing_mode.is_vertical();
    let trims = style.text_box_trim;
    let trim_start = trimmable && (trims.trims_start() || (cb.trim_start && pt + bt == 0.0));
    let trim_end = trimmable && (trims.trims_end() || (cb.trim_end && pb + bb == 0.0));
    // The block-axis intrinsic keywords take the content's block size, which a box whose block
    // size the block flow decides has (not a flex or grid item, a table box or cell, or a
    // replaced box: their own algorithm decides the size).
    let keyword_block = !replaced
        && !is_flex
        && !is_grid
        && !is_table
        && matches!(
            flow,
            Flow::Normal | Flow::Root | Flow::Float { .. } | Flow::Abs(_) | Flow::Atomic { .. }
        );
    let mut g = Geometry {
        h,
        pt,
        pb,
        bt,
        bb,
        mt,
        mb,
        min_h,
        max_h,
        height_kw: k.height.clone(),
        min_h_kw: k.min_height.clone(),
        max_h_kw: k.max_height.clone(),
        keyword_block,
        cb_height: match flow {
            Flow::Cell { base, .. } => base,
            _ => cb.height,
        },
        stretch_margins: smt + smb,
        box_sizing: style.box_sizing,
        specified_height: None,
        is_flex,
        is_grid,
        is_table,
        table_height: None,
        ratio_grow: false,
        separated_top: false,
        separated_bottom: false,
        fills: false,
        bfc: false,
        claims: false,
        takes_fixed: false,
        trim_start: false,
        trim_end: false,
    };
    g.trim_start = trim_start;
    g.trim_end = trim_end;
    g.table_height = match flow {
        Flow::Flex { height, .. } => height,
        Flow::Abs(a) => a.height,
        _ => hsize(&style.height.clone()),
    };
    g.specified_height = match flow {
        _ if g.is_table || matches!(flow, Flow::Cell { .. }) => None,
        Flow::Flex {
            height: Some(h), ..
        } => Some(non_negative(h)),
        Flow::Abs(a) => a.height,
        _ => hsize(&style.height.clone()).map(|h| g.clamp_h(h)),
    };
    if let Some(r) = style.aspect_ratio
        && g.specified_height.is_none()
        && !g.is_table
        // A `height` keyword that layout applies is not `auto`: the ratio does not derive
        // the height.
        && !(keyword_block && k.height.is_intrinsic())
        && matches!(
            flow,
            Flow::Normal | Flow::Atomic { .. } | Flow::Float { .. } | Flow::Flex { .. }
        )
    {
        apply_ratio_height(style, &mut g, r);
    }
    // `contain-intrinsic-height` (CSS Sizing 4 §5.1): the block size of a box with size
    // containment whose height is still auto. Explicit placement, flex/grid stretching
    // and aspect ratios have already supplied any definite height above.
    if g.specified_height.is_none()
        && !g.is_table
        && size_containment(style).1
        && let Some(len) = style.contain_intrinsic_height.length
    {
        g.specified_height = Some(g.clamp_h(non_negative(len)));
    }
    // A box that establishes a block formatting context does not collapse its margins with its
    // children's (CSS 2.1 §8.3.1), nor is it collapsed through.
    let bfc = is_root || g.is_flex || g.is_grid || g.is_table || establishes_bfc(style);
    g.bfc = bfc;
    g.separated_top = bfc || pt > 0.0 || bt > 0.0;
    g.separated_bottom = bfc || pb > 0.0 || bb > 0.0;
    let transformed = contains_positioned(style);
    g.claims = match flow {
        // The root element is a containing block when it is positioned (CSS 2.1 §10.1).
        Flow::Root
        | Flow::Normal
        | Flow::Float { .. }
        | Flow::Flex { .. }
        | Flow::Table { .. }
        | Flow::Cell { .. }
        | Flow::Atomic { claims: false, .. } => {
            matches!(style.position, Position::Relative | Position::Sticky) || transformed
        }
        Flow::Atomic { claims: true, .. } | Flow::Abs(_) => true,
    };
    g.takes_fixed = transformed && !matches!(flow, Flow::Root);
    g
}

/// Whether something other than `position` makes the box the containing block of its absolute and
/// fixed descendants: a transform, a `filter` (Filter Effects 1 §2), a `backdrop-filter` (Filter
/// Effects 2 §3), layout containment (it keeps positioned descendants inside an auto subtree), or
/// a `will-change` that names one of those properties (CSS Will Change 1 §2.1).
pub(crate) fn contains_positioned(style: &ComputedStyle) -> bool {
    style.has_transform()
        || !style.filter.is_empty()
        || !style.backdrop_filter.is_empty()
        || style.perspective.is_some()
        || style.has_layout_containment()
        || style.content_visibility != lode_css::ContentVisibility::Visible
        || style.will_change_containing_block()
}

/// A box with a rule of its own in quirks mode.
#[derive(Copy, Clone, Debug, PartialEq)]
enum QuirkyBox {
    Html,
    Body,
    /// A table cell.
    Cell,
}

/// The margins, border and padding above and below the content of the root element or `body`.
pub(crate) fn outer_edges(style: &ComputedStyle) -> f32 {
    let margins = resolve_margin(&style.margin.top, 0.0).unwrap_or(0.0)
        + resolve_margin(&style.margin.bottom, 0.0).unwrap_or(0.0);
    finite(margins + crate::aspect::vertical_edges(style, 0.0))
}

/// The geometry `g` of a `body` that is at least as high as the root element has room for beside
/// `around`, what is above its content and the margin below it.
#[inline(never)]
fn fill_body(g: &Geometry, around: f32) -> Geometry {
    let mut g = g.clone();
    let fill = g.cb_height.map_or(0.0, |h| h - around - g.pb - g.bb);
    g.min_h = g.min_h.max(finite(fill));
    g
}

/// Whether the `body` element with this style fills the root element in quirks mode.
fn body_fills(style: &ComputedStyle) -> bool {
    matches!(style.height, LengthPercentageAuto::Auto)
        && style.float == lode_css::Float::None
        && matches!(
            style.position,
            lode_css::Position::Static | lode_css::Position::Relative | lode_css::Position::Sticky
        )
}

/// Whether percentage heights go by what is around the box with this style, an `auto` high one,
/// in quirks mode (<https://quirks.spec.whatwg.org/#the-percentage-height-calculation-quirk>).
pub(crate) fn lets_percentages_out(style: &ComputedStyle) -> bool {
    matches!(style.height, LengthPercentageAuto::Auto)
        && !matches!(
            style.position,
            lode_css::Position::Absolute | lode_css::Position::Fixed
        )
        && matches!(
            style.display,
            Display::Block
                | Display::FlowRoot
                | Display::ListItem
                | Display::FlowRootListItem
                | Display::InlineBlock
        )
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// What percentage heights in `b` are of: its content height when that is definite. An
    /// anonymous block is passed over, its containing block counts (CSS 2.1 §9.2.1.1), but not
    /// the box with the content of a `fieldset`, which is lower than the fieldset by its legend.
    /// A table cell says itself (see [`Flow::Cell`]).
    fn percent_base(&self, b: &BoxNode, g: &Geometry) -> Option<f32> {
        let passed = match b.style.display {
            Display::Inline => b.kind == crate::BoxKind::AnonymousBlock,
            Display::TableCell => true,
            _ => false,
        };
        if g.specified_height.is_some() || !self.doc.quirks_mode() {
            return g.specified_height.or(g.cb_height.filter(|_| passed));
        }
        match self.quirky_box(b) {
            Some(kind) if kind == QuirkyBox::Html || g.fills => {
                (g.cb_height).map(|h| non_negative(h - outer_edges(&self.style_of(b))))
            }
            _ => (g.cb_height).filter(|_| passed || lets_percentages_out(&self.style_of(b))),
        }
    }

    /// The rule for `b` in quirks mode, `None` outside it and for most boxes.
    fn quirky_box(&self, b: &BoxNode) -> Option<QuirkyBox> {
        if !self.doc.quirks_mode() || b.kind == crate::BoxKind::AnonymousBlock {
            return None;
        }
        let e = self.doc.element(b.node?)?;
        match e.name.as_str() {
            "td" | "th" if b.style.display == Display::TableCell => Some(QuirkyBox::Cell),
            "html" if self.doc.document_element() == b.node => Some(QuirkyBox::Html),
            "body" if self.doc.body() == b.node => Some(QuirkyBox::Body),
            _ => None,
        }
    }
}

/// `aspect-ratio` with an auto height (CSS Box Sizing 4 §7, see [`crate::aspect`]): the height
/// follows from the used width, clamped by `min-height` / `max-height`.
#[inline(never)]
fn apply_ratio_height(style: &ComputedStyle, g: &mut Geometry, ratio: f32) {
    let hedges = g.h.padding.0 + g.h.padding.1 + g.h.border.0 + g.h.border.1;
    let h = crate::aspect::height_from_width(
        ratio,
        g.h.width,
        hedges,
        g.pt + g.pb + g.bt + g.bb,
        crate::aspect::ratio_box(style),
    );
    g.specified_height = Some(g.clamp_h(h));
    g.ratio_grow =
        matches!(style.min_height, LengthPercentageAuto::Auto) && !style.overflow_y.is_scrollable();
}

/// The automatic minimum size of a box whose height came from `aspect-ratio` (§7.2): at least
/// the height of its content (`content_h`), but never beyond `max-height`.
fn ratio_grown_height(g: &Geometry, height: f32, content_h: f32) -> f32 {
    if !g.ratio_grow {
        return height;
    }
    let content = g.max_h.map_or(content_h, |m| content_h.min(m));
    finite(height.max(content))
}

/// What the layout of a box's content has produced so far.
struct Flowed<'b> {
    children: Vec<LayoutBox>,
    lines: Vec<LineBox>,
    abs: Vec<PendingAbs<'b>>,
    /// Where the content box starts, once known.
    content_y: Option<f32>,
    /// Bottom of the in-flow content (border-box bottom of the last resolved child or last line).
    cursor: f32,
    /// Margins pending after the last in-flow content.
    pending: CollapsedMargin,
    /// The top margin of a box with clearance is in `pending`, which then stays inside this box
    /// (CSS 2.1 §8.3.1).
    pending_cleared: bool,
    has_content: bool,
    baseline: Option<f32>,
    first_baseline: Option<f32>,
    /// Baseline of the last in-flow line box or block-level child that has one (CSS Box
    /// Alignment 3 §9.1).
    last_baseline: Option<f32>,
    /// Index of the next out-of-flow child of the box to record.
    next_abs: usize,
    /// Indices into `abs` of the boxes recorded before the content top was resolved: margins
    /// that follow may still collapse into the margin above this box, so their static position
    /// is the content top once it is final (see [`BlockLayout::close_block`]).
    early_abs: Vec<usize>,
    /// The margins below this box that collapse with the ones above it when nothing in it keeps
    /// them apart (see [`BlockLayout::margins_after`]).
    following: Option<CollapsedMargin>,
    /// The used tracks of a grid container.
    tracks: Option<std::sync::Arc<crate::GridTracks>>,
}

impl<'b> Flowed<'b> {
    fn new(g: &Geometry, y: f32, top_set: CollapsedMargin) -> Self {
        let content_y = g
            .separated_top
            .then(|| finite(y + top_set.resolve() + g.bt + g.pt));
        Flowed {
            children: Vec::new(),
            lines: Default::default(),
            abs: Vec::new(),
            content_y,
            cursor: content_y.unwrap_or(y),
            pending: if g.separated_top {
                CollapsedMargin::default()
            } else {
                top_set
            },
            pending_cleared: false,
            has_content: false,
            baseline: None,
            first_baseline: None,
            last_baseline: None,
            next_abs: 0,
            early_abs: Vec::new(),
            following: None,
            tracks: None,
        }
    }

    /// The margins that end up above the content of this box, before that is known: those met so
    /// far and those `after` the current child ([`BlockLayout::margins_after`]).
    fn margins_with(&self, (set, end): (CollapsedMargin, MarginEnd)) -> CollapsedMargin {
        match self.following {
            Some(following) if end == MarginEnd::Open => set.join_set(following),
            _ => set,
        }
    }

    /// Records the out-of-flow children of `b` anchored at or before `upto` (static position: the
    /// content box's left edge, and `at_y`).
    fn record_abs(&mut self, b: &'b BoxNode, g: &Geometry, upto: usize, at_y: f32) {
        while let Some(a) = b.abs.get(self.next_abs).filter(|a| a.anchor <= upto) {
            if self.content_y.is_none() {
                self.early_abs.push(self.abs.len());
            }
            self.abs.push(PendingAbs::new(&a.node, g.h.content_x, at_y));
            self.next_abs += 1;
        }
    }

    /// Takes the layout of the next in-flow block child; `cleared`: where its margins start when it
    /// has clearance.
    fn absorb(
        &mut self,
        r: Box<BlockResult<'b>>,
        child_cb: ContainingBlock,
        cleared: Option<f32>,
        inline_relative: Option<&[lode_css::Edges<LengthPercentageAuto>]>,
    ) {
        let r = *r;
        self.abs.extend(r.abs);
        let mut child_box = r.layout;
        // The baseline of an inline-block is that of its last line, and a table has none.
        if r.baseline.is_some() && child_box.style.display != Display::Table {
            self.baseline = r.baseline;
        }
        if r.last_baseline.is_some() {
            self.last_baseline = r.last_baseline;
        }
        if !r.collapsed_through {
            let border_box = child_box.dimensions.border_box();
            if self.content_y.is_none() {
                self.content_y = Some(border_box.y);
            }
            self.cursor = finite(border_box.y + border_box.height);
            self.has_content = true;
            self.pending_cleared = false;
        } else if let Some(top) = cleared {
            // A collapsed-through box still moves down: the clearance above it is content
            // of this flow and its bottom edge reaches the float it clears (CSS 2.1 §9.5.2). Its
            // own margins, all in `margin_out`, collapse with those of the next box.
            self.cursor = top;
            self.pending_cleared = true;
            self.has_content = true;
        }
        self.pending = r.margin_out;
        self.first_baseline = self.first_baseline.or(r.first_baseline);
        // After the flow position was taken: siblings and the parent's height
        // do not see the offset.
        apply_relative(&mut child_box, child_cb);
        apply_inline_relative(&mut child_box, inline_relative, child_cb);
        self.children.push(child_box);
    }
}

/// Moves the laid-out float `child` to `at`, the corner of its margin box.
#[inline(never)]
fn settle_float(r: &mut BlockResult<'_>, child: &BoxNode, cb: ContainingBlock, at: (f32, f32)) {
    let m = r.layout.dimensions.margin_box();
    let (dx, dy) = (finite(at.0 - m.x), finite(at.1 - m.y));
    if dx != 0.0 || dy != 0.0 {
        translate(&mut r.layout, dx, dy);
        for a in &mut r.abs {
            a.shift(dx, dy);
        }
    }
    apply_relative(&mut r.layout, cb);
    apply_inline_relative(&mut r.layout, child.inline_relative.as_deref(), cb);
}

/// How content that is not as tall as its box is placed in it.
#[derive(Copy, Clone, Debug, PartialEq)]
struct ContentAlign {
    /// The part of the free space that is above the content.
    fraction: f32,
    /// Content that is taller than the box starts at its top.
    safe: bool,
}

impl ContentAlign {
    const START: ContentAlign = ContentAlign {
        fraction: 0.0,
        safe: true,
    };
}

/// Moves everything in a box down by `dy`, also the static positions of its out-of-flow boxes.
#[inline(never)]
fn shift_content(st: &mut Flowed<'_>, dy: f32) {
    for child in &mut st.children {
        crate::translate(child, 0.0, dy);
    }
    crate::translate_lines(&mut st.lines, dy);
    for a in &mut st.abs {
        a.shift(0.0, dy);
    }
    for y in [
        &mut st.baseline,
        &mut st.first_baseline,
        &mut st.last_baseline,
    ]
    .into_iter()
    .flatten()
    {
        *y = finite(*y + dy);
    }
}

pub(crate) struct BlockResult<'b> {
    pub layout: LayoutBox,
    /// Absolute y of the baseline of the last line box in this box's normal
    /// flow, if it has any (the baseline of an `inline-block`).
    pub baseline: Option<f32>,
    /// Margins that adjoin whatever follows this box (its bottom margin, possibly
    /// collapsed with its last child's and with margins collapsed through it).
    pub margin_out: CollapsedMargin,
    /// The box collapsed through: the incoming margins were not resolved and
    /// are part of `margin_out`.
    pub collapsed_through: bool,
    /// Baseline of the first line box in this box or its in-flow descendants.
    pub first_baseline: Option<f32>,
    /// Baseline of the last in-flow line box or block-level child that has one (CSS Box
    /// Alignment 3 §9.1): the baseline a `last baseline` alignment uses.
    pub last_baseline: Option<f32>,
    /// Out-of-flow descendants not claimed by a positioned box inside this one (all of them for
    /// a non-positioned box), in tree order.
    pub abs: Vec<PendingAbs<'b>>,
}

/// The pending out-of-flow boxes of [`BlockLayout::claim`], in flat tree order.
struct ClaimQueue<'b> {
    work: Vec<Option<PendingAbs<'b>>>,
    heap: BinaryHeap<Reverse<(u32, usize)>>,
    /// The `fixed` boxes passed up to the caller.
    rest: Vec<PendingAbs<'b>>,
    /// Built when the first box that needs it is resolved.
    index: Option<AnchorIndex>,
}

impl<'b> ClaimQueue<'b> {
    fn new(pending: Vec<PendingAbs<'b>>) -> Self {
        let work: Vec<Option<PendingAbs<'b>>> = pending.into_iter().map(Some).collect();
        let heap = work
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.as_ref().map(|p| Reverse((p.node.order.key, i))))
            .collect();
        ClaimQueue {
            work,
            heap,
            rest: Vec::new(),
            index: None,
        }
    }

    fn push(&mut self, p: PendingAbs<'b>) {
        let i = self.work.len();
        self.heap.push(Reverse((p.node.order.key, i)));
        self.work.push(Some(p));
    }

    /// The next box to lay out; `fixed` boxes go to `rest` unless `take_fixed`.
    fn next(&mut self, take_fixed: bool) -> Option<PendingAbs<'b>> {
        while let Some(Reverse((_, w))) = self.heap.pop() {
            let Some(p) = self.work[w].take() else {
                continue;
            };
            if p.node.style.position == Position::Fixed && !take_fixed {
                self.rest.push(p);
                continue;
            }
            return Some(p);
        }
        None
    }
}
/// Where a `claim` call appends the out-of-flow boxes it lays out.
pub(crate) enum ClaimTarget<'a> {
    /// The containing block's own box: appended to its `children`, and its subtree (with
    /// the boxes already appended) is searched for anchors.
    Box(&'a mut LayoutBox),
    /// A child list only (a containing block established by an inline element, which has
    /// no single box): no anchor is resolved, so `anchor()` uses its fallback.
    Children(&'a mut Vec<LayoutBox>),
}

/// One element box on the containing-block chain of an indexed anchor.
struct Anc {
    node: NodeId,
    order: u32,
    abs: bool,
    /// The next box toward the root (`None` for the topmost box, whose parent element is
    /// the initial containing block).
    parent: Option<usize>,
}

/// One laid-out anchor element in a containing block's index.
struct AnchorEntry {
    names: Vec<std::sync::Arc<str>>,
    /// The border box in document px.
    rect: Rect,
    anc: usize,
    node: NodeId,
}

/// The anchor elements of one containing block's laid-out subtree, with their
/// containing-block chains, for resolving `anchor()` (CSS Anchor Positioning 1 §2.3, §3.2).
/// Built only when a pending box uses `anchor()`, and bounded by [`MAX_ANCHOR_WORK`] and
/// the `MAX_ANCHOR_*` caps (see docs/SECURITY_MODEL.md).
#[derive(Default)]
pub(crate) struct AnchorIndex {
    ancestors: Vec<Anc>,
    entries: Vec<AnchorEntry>,
    by_node: NodeMap<usize>,
    /// The ancestor entry of the containing block's own box (the parent of boxes
    /// appended to it).
    root_anc: Option<usize>,
    /// The original containing block element of the positioned boxes being claimed.
    owner: Option<NodeId>,
}

impl AnchorIndex {
    fn build(root: &LayoutBox, owner: Option<NodeId>, budget: &Cell<usize>) -> Self {
        let mut idx = AnchorIndex {
            owner,
            ..AnchorIndex::default()
        };
        let mut stack: Vec<(&LayoutBox, Option<usize>, bool)> = vec![(root, None, true)];
        while let Some((b, parent, is_root)) = stack.pop() {
            if budget.get() == 0 {
                break;
            }
            budget.set(budget.get().saturating_sub(1));
            let child_parent = if let Some(node) = b.node {
                if idx.ancestors.len() >= MAX_ANCHOR_BOXES {
                    break;
                }
                let i = idx.ancestors.len();
                idx.ancestors.push(Anc {
                    node,
                    order: b.order.key,
                    abs: matches!(b.style.position, Position::Absolute | Position::Fixed),
                    parent,
                });
                if is_root {
                    idx.root_anc = Some(i);
                }
                if b.kind == crate::BoxKind::Block
                    && !b.style.anchor_name.is_empty()
                    && idx.entries.len() < MAX_ANCHOR_ENTRIES
                {
                    let e = idx.entries.len();
                    idx.entries.push(AnchorEntry {
                        names: b.style.anchor_name.to_vec(),
                        rect: b.dimensions.border_box(),
                        anc: i,
                        node,
                    });
                    idx.by_node.entry(node).or_insert(e);
                }
                Some(i)
            } else {
                parent
            };
            for c in b.children.iter().rev() {
                stack.push((c, child_parent, false));
            }
        }
        idx
    }

    /// Adds the anchors in a box just appended as a child of the containing block's box.
    fn add_subtree(&mut self, root: &LayoutBox, budget: &Cell<usize>) {
        let mut stack: Vec<(&LayoutBox, Option<usize>)> = vec![(root, self.root_anc)];
        while let Some((b, parent)) = stack.pop() {
            if budget.get() == 0 {
                break;
            }
            budget.set(budget.get().saturating_sub(1));
            let child_parent = if let Some(node) = b.node {
                if self.ancestors.len() >= MAX_ANCHOR_BOXES {
                    break;
                }
                let i = self.ancestors.len();
                self.ancestors.push(Anc {
                    node,
                    order: b.order.key,
                    abs: matches!(b.style.position, Position::Absolute | Position::Fixed),
                    parent,
                });
                if b.kind == crate::BoxKind::Block
                    && !b.style.anchor_name.is_empty()
                    && self.entries.len() < MAX_ANCHOR_ENTRIES
                {
                    let e = self.entries.len();
                    self.entries.push(AnchorEntry {
                        names: b.style.anchor_name.to_vec(),
                        rect: b.dimensions.border_box(),
                        anc: i,
                        node,
                    });
                    self.by_node.entry(node).or_insert(e);
                }
                Some(i)
            } else {
                parent
            };
            for c in b.children.iter().rev() {
                stack.push((c, child_parent));
            }
        }
    }

    /// Whether `scope` limits `name` (CSS Anchor Positioning 1 §2.2): `all` limits every
    /// name, a list limits the names it lists, and `none` limits nothing.
    fn scopes(scope: &AnchorScope, name: &str) -> bool {
        match scope {
            AnchorScope::None => false,
            AnchorScope::All => true,
            AnchorScope::Names(names) => names.iter().any(|n| &**n == name),
        }
    }

    /// The nearest `start` or DOM ancestor of `start` whose `anchor-scope` covers `name`,
    /// or `Ok(None)` when there is none within `MAX_ANCHOR_DOM` steps; `Err` when the
    /// anchor budget is exhausted.
    fn scoping_ancestor(
        start: Option<NodeId>,
        name: &str,
        doc: &Document,
        styles: &StyledDocument,
        budget: &Cell<usize>,
    ) -> Result<Option<NodeId>, ()> {
        let mut cur = start;
        let mut steps = 0;
        while let Some(n) = cur {
            if budget.get() == 0 {
                return Err(());
            }
            if steps >= MAX_ANCHOR_DOM {
                return Ok(None);
            }
            steps += 1;
            budget.set(budget.get().saturating_sub(1));
            if let Some(s) = styles.get(n)
                && Self::scopes(&s.anchor_scope, name)
            {
                return Ok(Some(n));
            }
            cur = doc.flat_parent(n);
        }
        Ok(None)
    }

    /// Whether `node` is `root` or a DOM descendant of it; `strict` excludes `root`.
    fn within(
        node: NodeId,
        root: NodeId,
        strict: bool,
        doc: &Document,
        budget: &Cell<usize>,
    ) -> bool {
        let mut cur = if strict {
            doc.flat_parent(node)
        } else {
            Some(node)
        };
        let mut steps = 0;
        while let Some(n) = cur {
            if n == root {
                return true;
            }
            if steps >= MAX_ANCHOR_DOM || budget.get() == 0 {
                return false;
            }
            steps += 1;
            budget.set(budget.get().saturating_sub(1));
            cur = doc.flat_parent(n);
        }
        false
    }

    /// Whether the anchor `e` with `name` is in scope for the positioned box's element
    /// `pos_node` (CSS Anchor Positioning 1 §2.2): a name defined by a scope element or
    /// its descendants is in scope only for the scope element's descendants, and a
    /// positioned box inside a scope element matches only anchors in that subtree.
    fn in_scope(
        &self,
        e: &AnchorEntry,
        name: &str,
        pos_node: Option<NodeId>,
        doc: &Document,
        styles: &StyledDocument,
        budget: &Cell<usize>,
    ) -> bool {
        // The anchor's own nearest scope must contain the positioned element.
        match Self::scoping_ancestor(Some(e.node), name, doc, styles, budget) {
            Err(()) => return false,
            Ok(Some(s)) => {
                let Some(pn) = pos_node else {
                    return false;
                };
                if !Self::within(pn, s, true, doc, budget) {
                    return false;
                }
            }
            Ok(None) => {}
        }
        // The positioned element's nearest scope must contain the anchor.
        let parent = pos_node.and_then(|pn| doc.flat_parent(pn));
        match Self::scoping_ancestor(parent, name, doc, styles, budget) {
            Err(()) => false,
            Ok(Some(s)) => Self::within(e.node, s, false, doc, budget),
            Ok(None) => true,
        }
    }

    /// The acceptable-anchor rules (CSS Anchor Positioning 1 §2.3): the anchor is not the
    /// positioned element or a descendant of it, is in scope for it, and is laid out
    /// strictly before it: it has the same original containing block (and is not
    /// absolutely positioned, or occurs earlier in tree order), or its containing block's
    /// element is acceptable in turn.
    #[allow(clippy::too_many_arguments)]
    fn acceptable(
        &self,
        e: &AnchorEntry,
        name: &str,
        pos_node: Option<NodeId>,
        pos_order: u32,
        doc: &Document,
        styles: &StyledDocument,
        budget: &Cell<usize>,
    ) -> bool {
        if !self.in_scope(e, name, pos_node, doc, styles, budget) {
            return false;
        }
        if let Some(pn) = pos_node {
            let mut cur = Some(e.node);
            let mut steps = 0;
            while let Some(n) = cur {
                if n == pn {
                    return false;
                }
                if steps >= MAX_ANCHOR_DOM || budget.get() == 0 {
                    break;
                }
                steps += 1;
                budget.set(budget.get().saturating_sub(1));
                cur = doc.flat_parent(n);
            }
        }
        let mut cur = Some(e.anc);
        let mut steps = 0;
        while let Some(i) = cur {
            if steps >= MAX_ANCHOR_CHAIN || budget.get() == 0 {
                return false;
            }
            steps += 1;
            budget.set(budget.get().saturating_sub(1));
            let a = &self.ancestors[i];
            // The index only holds boxes of the containing block's subtree that are
            // already laid out, so its root box (the containing block element itself)
            // and the boxes before it in the chain are acceptable.
            if a.parent.is_none() {
                return true;
            }
            let parent_elem = a.parent.map(|p| self.ancestors[p].node);
            if parent_elem == self.owner && (!a.abs || a.order < pos_order) {
                return true;
            }
            cur = a.parent;
        }
        false
    }

    /// Finds the target anchor element's border box for `name` (CSS Anchor Positioning 1
    /// §2.3): the nearest ancestor of the positioned element that satisfies the conditions,
    /// or else the last such element in tree order. `pos_node` and `pos_order` are the
    /// positioned box's element and tree-order key.
    fn find(
        &self,
        name: &str,
        pos_node: Option<NodeId>,
        pos_order: u32,
        doc: &Document,
        styles: &StyledDocument,
        budget: &Cell<usize>,
    ) -> Option<Rect> {
        if let Some(pn) = pos_node {
            let mut cur = doc.flat_parent(pn);
            let mut steps = 0;
            while let Some(n) = cur {
                if steps >= MAX_ANCHOR_DOM || budget.get() == 0 {
                    break;
                }
                steps += 1;
                budget.set(budget.get().saturating_sub(1));
                if let Some(&i) = self.by_node.get(&n) {
                    let e = &self.entries[i];
                    if e.names.iter().any(|x| &**x == name)
                        && self.acceptable(e, name, Some(pn), pos_order, doc, styles, budget)
                    {
                        return Some(e.rect);
                    }
                }
                cur = doc.flat_parent(n);
            }
        }
        let mut best: Option<(u32, Rect)> = None;
        for e in &self.entries {
            if budget.get() == 0 {
                break;
            }
            budget.set(budget.get().saturating_sub(1));
            if !e.names.iter().any(|x| &**x == name) {
                continue;
            }
            if !self.acceptable(e, name, pos_node, pos_order, doc, styles, budget) {
                continue;
            }
            let order = self.ancestors[e.anc].order;
            if best.is_none_or(|(o, _)| order >= o) {
                best = Some((order, e.rect));
            }
        }
        best.map(|(_, r)| r)
    }
}

/// The share of the free space before an out-of-flow box between two offsets with this
/// `justify-self` or `align-self`; `None` for one that is stretched. A `table` fits its content
/// also at `normal`.
fn self_alignment(a: Option<AlignItems>, table: bool) -> Option<f32> {
    match a {
        None | Some(AlignItems::Stretch) => table.then_some(0.0),
        Some(AlignItems::AnchorCenter | AlignItems::Center | AlignItems::SafeCenter) => Some(0.5),
        Some(
            AlignItems::End
            | AlignItems::FlexEnd
            | AlignItems::FlowEnd
            | AlignItems::SafeEnd
            | AlignItems::SafeFlexEnd
            | AlignItems::SelfEnd
            | AlignItems::Right
            | AlignItems::LastBaseline,
        ) => Some(1.0),
        Some(_) => Some(0.0),
    }
}

/// The share of the free space before the start edge of `mode` along the physical `axis`: `0` at
/// the min side (left or top) and `1` at the max side.
fn axis_start(axis: AnchorAxis, mode: (WritingMode, Direction)) -> f32 {
    if area_start_is_min(axis, mode) {
        0.0
    } else {
        1.0
    }
}

/// The share of the free space of an out-of-flow box's inset-modified containing block along a
/// physical axis for a self-alignment value (CSS Position 3 §4.3, CSS Box Alignment 3 §6.1.2 and
/// §6.2.2): `0` at the physical min side (left or top) and `1` at the max side. `None` when an
/// auto size is stretched. `start` and `end` follow the containing block's writing mode and
/// direction, `self-start` and `self-end` the box's own, and `left` / `right` the physical sides.
fn abs_alignment(
    a: Option<AlignItems>,
    table: bool,
    axis: AnchorAxis,
    container: (WritingMode, Direction),
    item: (WritingMode, Direction),
) -> Option<f32> {
    let (c_start, i_start) = (axis_start(axis, container), axis_start(axis, item));
    match a {
        None | Some(AlignItems::Stretch) => table.then_some(c_start),
        Some(AlignItems::AnchorCenter | AlignItems::Center | AlignItems::SafeCenter) => Some(0.5),
        Some(
            AlignItems::End
            | AlignItems::FlexEnd
            | AlignItems::FlowEnd
            | AlignItems::SafeEnd
            | AlignItems::SafeFlexEnd
            | AlignItems::LastBaseline,
        ) => Some(1.0 - c_start),
        Some(AlignItems::SelfStart) => Some(i_start),
        Some(AlignItems::SelfEnd) => Some(1.0 - i_start),
        Some(AlignItems::Left) => Some(0.0),
        Some(AlignItems::Right) => Some(1.0),
        Some(
            AlignItems::Start
            | AlignItems::FlexStart
            | AlignItems::FlowStart
            | AlignItems::Baseline,
        ) => Some(c_start),
    }
}

/// The effective `justify-self` of a block-level box in normal flow: its own, or its containing
/// block's `justify-items` when it is `auto`, with `left`, `right`, `self-start` and `self-end`
/// resolved against the item's and the container's directions (CSS Box Alignment 3 §6.1).
pub(crate) fn block_justify(style: &ComputedStyle, cb: ContainingBlock) -> AlignItems {
    let item_rtl = style.direction == lode_css::Direction::Rtl;
    style
        .justify_self
        .unwrap_or(cb.justify_items)
        .in_direction(item_rtl, cb.rtl)
}

/// The effective `justify-self` of a block in normal flow, unless it stretches it.
fn in_flow_align(style: &ComputedStyle, cb: ContainingBlock) -> Option<AlignItems> {
    let align = block_justify(style, cb);
    (align != AlignItems::Stretch).then_some(align)
}

/// Moves an out-of-flow box placed with a `bottom` offset or `auto` margins and an auto height
/// once its height is known.
fn adjust_abs_y(r: &mut BlockResult<'_>, known_y: Option<f32>, vertical: &AbsVertical) {
    if known_y.is_none() {
        // `bottom` with an auto height: the height is known only now.
        let h = r.layout.dimensions.content.height;
        if let Some((top, bottom)) = vertical.auto_margins {
            let edges = vertical.top.unwrap_or(0.0) + vertical.bottom.unwrap_or(0.0);
            let free = vertical.cb_height - edges - vertical.vedges - h;
            let (mt, mb) = AbsVertical::solve_margins(
                free,
                (!top).then_some(vertical.margins.0),
                (!bottom).then_some(vertical.margins.1),
            );
            let margin = &mut r.layout.dimensions.margin;
            (margin.top, margin.bottom) = (finite(mt), finite(mb));
        }
        let dy =
            finite(vertical.cb_y + vertical.margin_top(h) - r.layout.dimensions.margin_box().y);
        if dy != 0.0 {
            translate(&mut r.layout, 0.0, dy);
            for q in &mut r.abs {
                q.y = finite(q.y + dy);
            }
        }
    }
}

/// Whether an inset `v` is or contains an `anchor()` function.
fn is_anchor_inset_value(v: &LengthPercentageAuto) -> bool {
    match v {
        LengthPercentageAuto::Anchor(_) => true,
        LengthPercentageAuto::Calc(c) => c
            .anchors
            .iter()
            .any(|t| matches!(t, lode_css::AnchorTerm::Anchor(_))),
        _ => false,
    }
}

/// Whether an inset of `style` is an `anchor()` function.
pub(crate) fn has_anchor_inset(style: &ComputedStyle) -> bool {
    style.justify_self == Some(AlignItems::AnchorCenter)
        || style.align_self == Some(AlignItems::AnchorCenter)
        || is_anchor_inset_value(&style.inset.top)
        || is_anchor_inset_value(&style.inset.right)
        || is_anchor_inset_value(&style.inset.bottom)
        || is_anchor_inset_value(&style.inset.left)
}

/// Whether an inset of `style` is or contains an `anchor()` function (ignoring
/// `anchor-center` alignment).
fn has_anchor_inset_value(style: &ComputedStyle) -> bool {
    is_anchor_inset_value(&style.inset.top)
        || is_anchor_inset_value(&style.inset.right)
        || is_anchor_inset_value(&style.inset.bottom)
        || is_anchor_inset_value(&style.inset.left)
}

/// Whether a sizing, margin or inset property of `style` is an `anchor-size()` function.
pub(crate) fn has_anchor_size(style: &ComputedStyle) -> bool {
    let is = |v: &LengthPercentageAuto| v.has_anchor_size();
    is(&style.width)
        || is(&style.height)
        || is(&style.min_width)
        || is(&style.max_width)
        || is(&style.min_height)
        || is(&style.max_height)
        || is(&style.margin.top)
        || is(&style.margin.right)
        || is(&style.margin.bottom)
        || is(&style.margin.left)
        || is(&style.inset.top)
        || is(&style.inset.right)
        || is(&style.inset.bottom)
        || is(&style.inset.left)
}

/// The physical axis of an `anchor-size()` function whose size keyword is omitted: the
/// axis of the property it is used in (CSS Anchor Positioning 1 §5.1).
#[derive(Copy, Clone, PartialEq)]
enum AnchorAxis {
    Horizontal,
    Vertical,
}

/// The physical anchor axis of the logical size keyword `inline` (or `block`) in `mode`
/// (CSS Anchor Positioning 1 §5.1): the inline axis is horizontal under `horizontal-tb`
/// and vertical under `vertical-rl` and `vertical-lr`, and the block axis the reverse.
fn logical_axis(mode: WritingMode, inline: bool) -> AnchorAxis {
    if inline != mode.is_vertical() {
        AnchorAxis::Horizontal
    } else {
        AnchorAxis::Vertical
    }
}

/// The inset property an `anchor()` function is used in.
#[derive(Copy, Clone, PartialEq)]
enum InsetSide {
    Top,
    Right,
    Bottom,
    Left,
}

/// The context of resolving one anchor function or fallback for a positioned box
/// (CSS Anchor Positioning 1 §3.1, §5.1): the box's containing block and anchor lookup
/// (bounded by the anchor work budget), the property's inset side and axis and percentage
/// basis, and the remaining anchor-function nesting depth (bounded by
/// [`MAX_ANCHOR_DEPTH`](lode_css::MAX_ANCHOR_DEPTH)).
#[derive(Copy, Clone)]
struct AnchorResolve<'a> {
    cb: Rect,
    owner: Option<NodeId>,
    anchors: Option<&'a AnchorIndex>,
    pos_node: Option<NodeId>,
    pos_order: u32,
    pos_style: &'a ComputedStyle,
    /// The inset side the value is used in; `None` outside the inset properties.
    side: Option<InsetSide>,
    /// The physical axis of the property, for an omitted `anchor-size()` keyword.
    axis: AnchorAxis,
    /// The percentage basis of the property, in px.
    base: f32,
    /// How many nested anchor functions may still be resolved through fallbacks.
    depth: usize,
}

/// Resolves a logical `<anchor-side>` of `anchor()` to a physical side for the inset
/// property `inset` (CSS Anchor Positioning 1 §3.2). `inside` and `outside` follow the
/// inset's side (the same side and the opposite); `start` and `end` use the writing mode
/// and direction of the positioned box's containing block `cb`; `self-start` and
/// `self-end` use those of the positioned box `own`.
fn resolve_anchor_side(
    anchor: lode_css::AnchorSide,
    inset: InsetSide,
    own: (WritingMode, Direction),
    cb: (WritingMode, Direction),
) -> lode_css::AnchorSide {
    use lode_css::AnchorSide;
    let vertical = matches!(inset, InsetSide::Top | InsetSide::Bottom);
    match anchor {
        AnchorSide::Inside => match inset {
            InsetSide::Top => AnchorSide::Top,
            InsetSide::Right => AnchorSide::Right,
            InsetSide::Bottom => AnchorSide::Bottom,
            InsetSide::Left => AnchorSide::Left,
        },
        AnchorSide::Outside => match inset {
            InsetSide::Top => AnchorSide::Bottom,
            InsetSide::Right => AnchorSide::Left,
            InsetSide::Bottom => AnchorSide::Top,
            InsetSide::Left => AnchorSide::Right,
        },
        AnchorSide::Start | AnchorSide::End | AnchorSide::SelfStart | AnchorSide::SelfEnd => {
            let (wm, dir) = if matches!(anchor, AnchorSide::Start | AnchorSide::End) {
                cb
            } else {
                own
            };
            // Whether the inset's physical axis is the writing mode's inline axis
            // (horizontal in horizontal-tb, vertical in vertical-rl and vertical-lr).
            let inline = vertical == wm.is_vertical();
            let (start, end) = if inline {
                match (wm, dir) {
                    (WritingMode::HorizontalTb, Direction::Ltr) => {
                        (AnchorSide::Left, AnchorSide::Right)
                    }
                    (WritingMode::HorizontalTb, Direction::Rtl) => {
                        (AnchorSide::Right, AnchorSide::Left)
                    }
                    (_, Direction::Ltr) => (AnchorSide::Top, AnchorSide::Bottom),
                    (_, Direction::Rtl) => (AnchorSide::Bottom, AnchorSide::Top),
                }
            } else {
                match wm {
                    WritingMode::HorizontalTb => (AnchorSide::Top, AnchorSide::Bottom),
                    WritingMode::VerticalRl => (AnchorSide::Right, AnchorSide::Left),
                    WritingMode::VerticalLr => (AnchorSide::Left, AnchorSide::Right),
                }
            };
            if matches!(anchor, AnchorSide::Start | AnchorSide::SelfStart) {
                start
            } else {
                end
            }
        }
        other => other,
    }
}

/// The alignment of a `position-area` box in one axis (CSS Anchor Positioning 1 §4.1):
/// a fraction of the free space of the inset-modified containing block (0 its physical
/// start edge, 1 its end), or centring the margin box over the default anchor box.
#[derive(Copy, Clone, Debug)]
enum AreaAlign {
    Stretch,
    Fraction(f32),
    /// The anchor box's centre in the axis, in document px.
    AnchorCenter(f32),
}

/// How a `position-area` keyword selects tracks along a physical axis, in the logical
/// order of the containing block's writing mode.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum AreaTrack {
    Start,
    Center,
    End,
    SpanStart,
    SpanEnd,
    SpanAll,
}

/// A resolved `position-area` (CSS Anchor Positioning 1 §3.1.1): the area of the
/// position-area grid that is the positioned box's containing block, the selected tracks
/// and the default anchor box (all in document px).
#[derive(Copy, Clone, Debug)]
struct AreaPlacement {
    rect: Rect,
    anchor: Rect,
    horizontal: AreaTrack,
    vertical: AreaTrack,
    cb_mode: (WritingMode, Direction),
}

/// Whether the logical start side of the physical `axis` is its minimum (left/top) physical
/// edge, in `mode`.
fn area_start_is_min(axis: AnchorAxis, mode: (WritingMode, Direction)) -> bool {
    let (wm, dir) = mode;
    let inline = (axis == AnchorAxis::Horizontal) != wm.is_vertical();
    if inline {
        dir == Direction::Ltr
    } else {
        matches!(wm, WritingMode::HorizontalTb | WritingMode::VerticalLr)
    }
}

/// Converts a physical side (`min`: left/top vs right/bottom) and span of one physical
/// axis to the containing block's logical track.
fn area_track(
    axis: AnchorAxis,
    min: bool,
    span: bool,
    cb_mode: (WritingMode, Direction),
) -> AreaTrack {
    let start = min == area_start_is_min(axis, cb_mode);
    match (start, span) {
        (true, false) => AreaTrack::Start,
        (true, true) => AreaTrack::SpanStart,
        (false, false) => AreaTrack::End,
        (false, true) => AreaTrack::SpanEnd,
    }
}

/// The track selected by one keyword of the physical/x/y family along `axis`.
fn area_xy_track(
    k: PositionAreaAxis,
    axis: AnchorAxis,
    cb_mode: (WritingMode, Direction),
    own_mode: (WritingMode, Direction),
) -> AreaTrack {
    use PositionAreaAxis as A;
    let side = |min: bool, span: bool| area_track(axis, min, span, cb_mode);
    let selected = |k: PositionAreaAxis, min: bool, span: bool| match k {
        A::XStart | A::YStart | A::SpanXStart | A::SpanYStart => side(min, span),
        A::XEnd | A::YEnd | A::SpanXEnd | A::SpanYEnd => side(!min, span),
        A::SelfXStart | A::SelfYStart | A::SpanSelfXStart | A::SpanSelfYStart => {
            let m = area_start_is_min(axis, own_mode);
            side(m, span)
        }
        A::SelfXEnd | A::SelfYEnd | A::SpanSelfXEnd | A::SpanSelfYEnd => {
            let m = area_start_is_min(axis, own_mode);
            side(!m, span)
        }
        _ => side(min, span),
    };
    match k {
        A::Center => AreaTrack::Center,
        A::SpanAll => AreaTrack::SpanAll,
        A::Left if axis == AnchorAxis::Horizontal => side(true, false),
        A::Right if axis == AnchorAxis::Horizontal => side(false, false),
        A::SpanLeft if axis == AnchorAxis::Horizontal => side(true, true),
        A::SpanRight if axis == AnchorAxis::Horizontal => side(false, true),
        A::Top if axis == AnchorAxis::Vertical => side(true, false),
        A::Bottom if axis == AnchorAxis::Vertical => side(false, false),
        A::SpanTop if axis == AnchorAxis::Vertical => side(true, true),
        A::SpanBottom if axis == AnchorAxis::Vertical => side(false, true),
        A::XStart | A::XEnd | A::SpanXStart | A::SpanXEnd => {
            let min = area_start_is_min(axis, cb_mode);
            let start = matches!(k, A::XStart | A::SpanXStart);
            let span = matches!(k, A::SpanXStart | A::SpanXEnd);
            selected(k, if start { min } else { !min }, span)
        }
        A::YStart | A::YEnd | A::SpanYStart | A::SpanYEnd => {
            let min = area_start_is_min(axis, cb_mode);
            let start = matches!(k, A::YStart | A::SpanYStart);
            let span = matches!(k, A::SpanYStart | A::SpanYEnd);
            selected(k, if start { min } else { !min }, span)
        }
        A::SelfXStart
        | A::SelfXEnd
        | A::SpanSelfXStart
        | A::SpanSelfXEnd
        | A::SelfYStart
        | A::SelfYEnd
        | A::SpanSelfYStart
        | A::SpanSelfYEnd => {
            let start = matches!(
                k,
                A::SelfXStart | A::SpanSelfXStart | A::SelfYStart | A::SpanSelfYStart
            );
            let span = matches!(
                k,
                A::SpanSelfXStart | A::SpanSelfXEnd | A::SpanSelfYStart | A::SpanSelfYEnd
            );
            let min = area_start_is_min(axis, own_mode);
            selected(k, if start { min } else { !min }, span)
        }
        _ => AreaTrack::Center,
    }
}

/// The track selected by a logical block/inline keyword (already normalized to its edge
/// name) along the physical `axis`.
fn area_logical_track(
    k: PositionAreaAxis,
    axis: AnchorAxis,
    mode: (WritingMode, Direction),
    cb_mode: (WritingMode, Direction),
) -> AreaTrack {
    use PositionAreaAxis as A;
    let min = area_start_is_min(axis, mode);
    match k {
        A::Center => AreaTrack::Center,
        A::SpanAll => AreaTrack::SpanAll,
        A::Start => area_track(axis, min, false, cb_mode),
        A::End => area_track(axis, !min, false, cb_mode),
        A::SpanStart => area_track(axis, min, true, cb_mode),
        A::SpanEnd => area_track(axis, !min, true, cb_mode),
        _ => AreaTrack::Center,
    }
}

/// The physical interval of `track` in the position-area grid along one axis
/// (CSS Anchor Positioning 1 §3.1.1).
fn area_interval(
    cb_min: f32,
    cb_max: f32,
    a_min: f32,
    a_max: f32,
    axis: AnchorAxis,
    cb_mode: (WritingMode, Direction),
    track: AreaTrack,
) -> (f32, f32) {
    let (line0, line1, line2, line3) = if area_start_is_min(axis, cb_mode) {
        (cb_min.min(a_min), a_min, a_max, cb_max.max(a_max))
    } else {
        (cb_max.max(a_max), a_max, a_min, cb_min.min(a_min))
    };
    let pair = |p: f32, q: f32| (p.min(q), p.max(q));
    match track {
        AreaTrack::Start => pair(line0, line1),
        AreaTrack::Center => pair(line1, line2),
        AreaTrack::End => pair(line2, line3),
        AreaTrack::SpanStart => pair(line0, line2),
        AreaTrack::SpanEnd => pair(line1, line3),
        AreaTrack::SpanAll => pair(line0, line3),
    }
}

/// The `position-area` alignment of one physical axis: the user's self-alignment property
/// if set, else the area-specific default alignment (CSS Anchor Positioning 1 §4.1). With
/// only one auto inset the alignment is towards the non-auto inset's edge.
fn area_align_axis(
    style: &ComputedStyle,
    axis: AnchorAxis,
    track: AreaTrack,
    cb_mode: (WritingMode, Direction),
    auto_start: bool,
    auto_end: bool,
    anchor_center: f32,
) -> AreaAlign {
    let start_fraction = if area_start_is_min(axis, cb_mode) {
        0.0
    } else {
        1.0
    };
    if auto_start != auto_end {
        // Exactly one inset is auto: align towards the non-auto inset's edge.
        return AreaAlign::Fraction(if auto_start { 1.0 } else { 0.0 });
    }
    let inline_axis = if cb_mode.0.is_vertical() {
        AnchorAxis::Vertical
    } else {
        AnchorAxis::Horizontal
    };
    let user = if axis == inline_axis {
        style.justify_self
    } else {
        style.align_self
    };
    if let Some(a) = user {
        let rtl = |d| d == Direction::Rtl;
        let a = if axis == inline_axis {
            a.in_direction(rtl(style.direction), rtl(cb_mode.1))
        } else {
            a
        };
        return match a {
            AlignItems::AnchorCenter => AreaAlign::AnchorCenter(anchor_center),
            AlignItems::Stretch => AreaAlign::Stretch,
            AlignItems::Center | AlignItems::SafeCenter => AreaAlign::Fraction(0.5),
            AlignItems::Start
            | AlignItems::FlexStart
            | AlignItems::FlowStart
            | AlignItems::SelfStart
            | AlignItems::Left
            | AlignItems::Baseline
            | AlignItems::LastBaseline => AreaAlign::Fraction(start_fraction),
            AlignItems::End
            | AlignItems::FlexEnd
            | AlignItems::FlowEnd
            | AlignItems::SelfEnd
            | AlignItems::Right
            | AlignItems::SafeEnd
            | AlignItems::SafeFlexEnd => AreaAlign::Fraction(1.0 - start_fraction),
        };
    }
    match track {
        AreaTrack::Center => AreaAlign::Fraction(0.5),
        AreaTrack::SpanAll => AreaAlign::AnchorCenter(anchor_center),
        AreaTrack::Start | AreaTrack::SpanStart => AreaAlign::Fraction(1.0 - start_fraction),
        AreaTrack::End | AreaTrack::SpanEnd => AreaAlign::Fraction(start_fraction),
    }
}

pub(crate) struct BlockLayout<'a, T> {
    pub doc: &'a Document,
    /// Computed styles of the document's elements: read for `anchor-scope` and the
    /// writing mode of the positioned box and its containing block.
    pub styles: &'a StyledDocument,
    pub text: &'a T,
    /// The loaded images layout may need (`shape-outside: url()`).
    pub images: &'a crate::ImageMap,
    /// Shaped text kept between layouts of the document (see [`crate::LayoutCache`]).
    pub cache: Option<&'a crate::LayoutCache>,
    /// Flex item re-layouts still allowed in this layout pass (see
    /// [`crate::flex::MAX_FLEX_RELAYOUTS`]).
    pub flex_budget: std::cell::Cell<usize>,
    /// Work done so far in this pass (boxes laid out, plus the text of their lines); the flex
    /// and grid re-layouts are charged by it.
    pub block_layouts: Cell<usize>,
    /// Blocks laid out by a pass of their own (cache hits are not counted).
    pub blocks_begun: Cell<usize>,
    /// Work the flex item re-layouts may still spend
    /// ([`crate::flex::MAX_FLEX_RELAYOUT_WORK`]).
    pub flex_relayout_work: Cell<usize>,
    /// Work the re-layouts of stretched grid items may still spend
    /// ([`crate::grid::MAX_GRID_RELAYOUT_WORK`]).
    pub grid_relayout_work: Cell<usize>,
    /// Tracks grid containers may still create in this layout pass
    /// ([`crate::grid::MAX_GRID_TRACK_BUDGET`]).
    pub grid_track_budget: Cell<usize>,
    /// Layout work (boxes and text) the measuring and re-layouts of grid items may still spend
    /// in this layout pass ([`crate::grid::MAX_GRID_MEASURE_WORK`]).
    pub grid_measure_work: Cell<usize>,
    /// How many grid measuring layouts are running inside each other. Work done while two or
    /// more are running (a grid measured while measuring an item of another grid) is charged
    /// to [`Self::grid_measure_work`]; a grid that is not inside another grid's measuring is
    /// never charged or cut short.
    pub grid_measure_depth: Cell<u32>,
    /// The parent tracks of the subgrid boxes being laid out, innermost last
    /// ([`crate::grid::SubgridContext`]).
    pub subgrid: std::cell::RefCell<Vec<crate::grid::SubgridContext>>,
    /// The height of the initial containing block: the inline size an auto-height vertical box
    /// takes when its containing block has no definite height (see [`crate::vertical`]).
    pub icb_height: f32,
    /// The width of the initial containing block: the fallback available inline size of a
    /// horizontal box inside a vertical one whose containing block's width is indefinite
    /// (see [`crate::vertical`]).
    pub icb_width: f32,
    /// Greater than 0 while the transposed copy of a vertical box is laid out: the block cache
    /// is bypassed (its entries are keyed by boxes of the real tree).
    pub vertical_depth: Cell<u32>,
    /// The writing mode of the vertical block whose transposed subtree is being laid out
    /// (`None` outside one): inline layout turns text into vertical columns per fragment.
    pub vertical_mode: Cell<Option<WritingMode>>,
    /// The horizontal boxes of the transposed subtrees being laid out, each with its physical
    /// layout keyed by the address of its transposed box (see [`crate::vertical`]).
    pub vertical_orthogonal: std::cell::RefCell<Vec<HashMap<usize, LayoutBox>>>,
    /// Inline box fragments this layout pass may still create
    /// ([`crate::inline::MAX_INLINE_BOX_FRAGMENTS`]).
    pub inline_box_budget: Cell<usize>,
    /// The number of the box generation that made the boxes, when they are kept.
    pub pass: u32,
    /// Out-of-flow boxes laid out so far (against [`MAX_ABS_BOXES`]).
    pub abs_count: Cell<usize>,
    /// Anchor search work left in this layout pass (against [`MAX_ANCHOR_WORK`]).
    pub anchor_work: Cell<usize>,
    /// Position try fallback layouts left in this pass (against [`MAX_POSITION_TRY_LAYOUTS`]).
    pub position_try_layouts: Cell<usize>,
    /// Style overrides of boxes laid out with a position try fallback style: the address of
    /// the box and its style, innermost last.
    pub style_overrides: std::cell::RefCell<Vec<(usize, SharedStyle)>>,
    /// The floats of the block formatting context being laid out, in absolute coordinates. A
    /// box that establishes a block formatting context swaps in an empty set while its content
    /// is laid out ([`Self::layout_block`]); the others, in normal flow, share the set of their
    /// parent, so floats reach nested blocks (CSS 2.1 §9.5).
    pub floats: std::cell::RefCell<Floats>,
    /// Handed from [`Self::place_child`] to [`Self::begin_block`] of an empty box: the margins
    /// after it (see [`Flowed::following`]).
    pub following: Cell<Option<CollapsedMargin>>,
    /// The sides ([`side_bit`]) with a float laid out before the first content of its parent and
    /// of the boxes it is in up to here, when the next box may clear it: such a float moves with
    /// the margins that follow, so `clear` always clears it, whatever the margin of its box.
    pub adjoining: Cell<u8>,
    /// Floats laid out ahead of the text before them that may still be (see
    /// [`MAX_FLOAT_RELAYOUTS`]).
    pub float_relayouts: Cell<usize>,
    /// The outermost element whose style a percentage height needed since the last box around it
    /// was measured ([`Self::covers_heights`]).
    pub heights_from: Cell<Option<NodeId>>,
    /// Content intrinsic widths by box address ([`Self::content_intrinsic`]), so that every box
    /// is measured once per layout, not once per ancestor that measures it.
    pub intrinsics:
        std::cell::RefCell<std::collections::HashMap<usize, crate::intrinsic::Intrinsic>>,
    /// What the auto-height layouts of flex and grid items measured, by box address and the
    /// sizes they were laid out at ([`Self::measure_auto`]), so that a container laid out again
    /// (for example with a stretched height) does not lay its items' subtrees out again only to
    /// measure them.
    pub item_sizes: std::cell::RefCell<
        std::collections::HashMap<crate::flex::ItemSizeKey, crate::flex::ItemSize>,
    >,
    /// Column metrics of the tables measured so far, by box address (see [`crate::table`]).
    pub table_cache:
        std::cell::RefCell<std::collections::HashMap<usize, std::rc::Rc<TableMetrics>>>,
}

pub(crate) fn resolve_lp(v: &LengthPercentage, base: f32) -> f32 {
    match *v {
        LengthPercentage::Px(px) => non_negative(px),
        LengthPercentage::Percent(p) => non_negative(p / 100.0 * base),
        LengthPercentage::Calc(ref c) => non_negative(c.resolve(base)),
    }
}

/// Margins: auto resolves to `None` (decided by the caller), percentages
/// against the containing block width; negative values are allowed.
pub(crate) fn resolve_margin(v: &LengthPercentageAuto, base: f32) -> Option<f32> {
    match *v {
        LengthPercentageAuto::Px(px) => Some(finite(px)),
        LengthPercentageAuto::Percent(p) => Some(finite(p / 100.0 * base)),
        LengthPercentageAuto::Calc(ref c) => resolve_calc_px(c, Some(base)),
        // `anchor()` is not valid in margins; resolve its fallback if one is present.
        LengthPercentageAuto::Anchor(ref a) => a
            .fallback
            .as_ref()
            .and_then(|f| resolve_fallback(f, Some(base))),
        // An `anchor-size()` outside an absolutely positioned box's layout is unresolvable:
        // its fallback applies, else the initial `0` (CSS Anchor Positioning 1 §5.1.1).
        LengthPercentageAuto::AnchorSize(ref a) => Some(
            a.fallback
                .as_ref()
                .and_then(|f| resolve_fallback(f, Some(base)))
                .unwrap_or(0.0),
        ),
        LengthPercentageAuto::Auto => None,
    }
}

/// A `calc()` in px against `base`; an anchor-function term inside it is unresolvable here
/// and uses its fallback, else `0`.
fn resolve_calc_px(c: &lode_css::Calc, base: Option<f32>) -> Option<f32> {
    if c.has_anchors() {
        return match c.resolve_with_fallbacks(base) {
            LengthPercentageAuto::Px(p) => Some(finite(p)),
            LengthPercentageAuto::Percent(p) => base.map(|b| finite(p / 100.0 * b)),
            LengthPercentageAuto::Calc(c) => base.map(|b| finite(c.resolve(b))),
            _ => None,
        };
    }
    base.map(|b| finite(c.resolve(b)))
}

/// The fallback of an `anchor()` or `anchor-size()` value when no anchor lookup is available:
/// a `<length-percentage>` (whose math functions use the terms' fallbacks), or a nested
/// anchor function, which recursively uses its own fallback.
fn resolve_fallback(v: &LengthPercentageAuto, base: Option<f32>) -> Option<f32> {
    match *v {
        LengthPercentageAuto::Px(px) => Some(finite(px)),
        LengthPercentageAuto::Percent(p) => base.map(|b| finite(p / 100.0 * b)),
        LengthPercentageAuto::Calc(ref c) => resolve_calc_px(c, base),
        LengthPercentageAuto::Anchor(ref a) => {
            a.fallback.as_ref().and_then(|f| resolve_fallback(f, base))
        }
        LengthPercentageAuto::AnchorSize(ref a) => {
            a.fallback.as_ref().and_then(|f| resolve_fallback(f, base))
        }
        LengthPercentageAuto::Auto => None,
    }
}

pub(crate) fn resolve_size(v: &LengthPercentageAuto, base: Option<f32>) -> Option<f32> {
    match *v {
        LengthPercentageAuto::Px(px) => Some(non_negative(px)),
        LengthPercentageAuto::Percent(p) => base.map(|b| non_negative(p / 100.0 * b)),
        // Like a percentage, a calc() with one is `auto` when the basis is unknown.
        LengthPercentageAuto::Calc(ref c) => resolve_calc_px(c, base).map(non_negative),
        // Unresolvable outside an absolutely positioned box's layout: the fallback applies,
        // else the initial value (`auto`; CSS Anchor Positioning 1 §5.1.1).
        LengthPercentageAuto::Anchor(ref a) => {
            a.fallback.as_ref().and_then(|f| resolve_fallback(f, base))
        }
        LengthPercentageAuto::AnchorSize(ref a) => {
            a.fallback.as_ref().and_then(|f| resolve_fallback(f, base))
        }
        LengthPercentageAuto::Auto => None,
    }
}

/// Horizontal box model (CSS 2.1 §10.3.3): returns content x, width and the
/// horizontal edges (padding, border, margin) as (left, right) pairs.
#[derive(Clone, Copy)]
struct Horizontal {
    content_x: f32,
    width: f32,
    padding: (f32, f32),
    border: (f32, f32),
    margin: (f32, f32),
}

/// A `width`/`height`-like value as a content-box size: `border-box` sizes lose the
/// padding and border (floored at 0). `None` for `auto`/`none` and for percentages of
/// an indefinite base.
/// A `min-width` / `min-height` content-box size: a percentage, or a `calc()` with one, of an
/// unknown basis counts as 0 (so `calc(5em - 0%)` is still 5em; CSS Sizing 3 §5.2.1).
#[inline(never)]
pub(crate) fn content_min_size(
    v: &LengthPercentageAuto,
    base: Option<f32>,
    edges: f32,
    sizing: BoxSizing,
) -> Option<f32> {
    content_size(v, base.or(Some(0.0)), edges, sizing)
}

pub(crate) fn content_size(
    v: &LengthPercentageAuto,
    base: Option<f32>,
    edges: f32,
    sizing: BoxSizing,
) -> Option<f32> {
    let s = resolve_size(v, base)?;
    Some(match sizing {
        BoxSizing::ContentBox => s,
        BoxSizing::BorderBox => non_negative(s - edges),
    })
}

/// `stretch` / `stretch()` as a content-box block size (CSS Box Sizing 4 §4.2): the
/// stretch-fit into `base` (CSS Sizing 3 §4.2: the base minus margins, border and padding,
/// floored at zero). `None` when `kw` is not a stretch keyword, or when `stretch` / a
/// percentage `stretch()` has an indefinite base and so behaves as `auto`.
pub(crate) fn stretch_block_size(
    kw: &SizeKeyword,
    base: Option<f32>,
    edges: f32,
    margins: f32,
) -> Option<f32> {
    let size = match kw {
        SizeKeyword::Stretch => base?,
        SizeKeyword::StretchLp(l) => content_size(&lp_to_lpa(l), base, 0.0, BoxSizing::ContentBox)?,
        _ => return None,
    };
    Some(non_negative(finite(size - margins - edges)))
}

/// The content-box (minimum, maximum) block-size limits of `style`: stretch keywords resolve
/// against `stretch_base` (the flex line or grid area height), ordinary lengths and
/// percentages against `normal_base` (the containing block height).
pub(crate) fn block_limits(
    style: &ComputedStyle,
    stretch_base: Option<f32>,
    normal_base: Option<f32>,
    edges: f32,
    margins: f32,
) -> (f32, f32) {
    let k = &style.size_keywords;
    let min = stretch_block_size(&k.min_height, stretch_base, edges, margins)
        .or_else(|| content_min_size(&style.min_height, normal_base, edges, style.box_sizing))
        .unwrap_or(0.0);
    let max = stretch_block_size(&k.max_height, stretch_base, edges, margins)
        .or_else(|| content_size(&style.max_height, normal_base, edges, style.box_sizing))
        .unwrap_or(MAX_COORD);
    (non_negative(finite(min)), non_negative(finite(max)))
}

/// `lp` as a [`LengthPercentageAuto`], for the shared size resolution.
pub(crate) fn lp_to_lpa(v: &LengthPercentage) -> LengthPercentageAuto {
    match *v {
        LengthPercentage::Px(p) => LengthPercentageAuto::Px(p),
        LengthPercentage::Percent(p) => LengthPercentageAuto::Percent(p),
        LengthPercentage::Calc(ref c) => LengthPercentageAuto::Calc(c.clone()),
    }
}

/// An intrinsic size keyword as a content-box width (CSS Box Sizing 3 §2.1; `c` is the content
/// box's min-/max-content width, which already excludes padding and border, so `box-sizing` only
/// matters for the `L` of `fit-content(L)`). `avail` is the space left in the containing block
/// for `fit-content` and `stretch`; without one (intrinsic contributions) they and percentages
/// against an unknown `base` act as `auto` (`None`). `margins` is the resolved left and right
/// margin of the box, taken off the `stretch(L)` argument (CSS Box Sizing 4 §4.2: `box-sizing`
/// does not change the stretch-fit size).
pub(crate) fn keyword_width(
    kw: &SizeKeyword,
    c: Intrinsic,
    avail: Option<f32>,
    base: Option<f32>,
    edges: f32,
    margins: f32,
    sizing: BoxSizing,
) -> Option<f32> {
    let fit = |limit: f32| finite(c.max.min(c.min.max(limit)));
    match kw {
        SizeKeyword::None => None,
        SizeKeyword::MinContent => Some(c.min),
        SizeKeyword::MaxContent => Some(c.max),
        SizeKeyword::FitContent => avail.map(fit),
        // A percentage of an unknown base (an intrinsic contribution) counts 0, so the result is
        // the min-content width (CSS Box Sizing 3 §5.2.1).
        SizeKeyword::FitContentLp(l) => Some(fit(
            content_size(&lp_to_lpa(l), base, edges, sizing).unwrap_or(0.0)
        )),
        SizeKeyword::Stretch => avail.map(|a| non_negative(finite(a))),
        SizeKeyword::StretchLp(l) => stretch_lp_width(l, base, edges, margins),
        SizeKeyword::CalcSize(cs) => calc_size_width(cs, c, avail, base, edges, sizing, 0),
    }
}

/// `stretch(<length-percentage>)` as a content-box width: the argument (a percentage of the
/// containing block width `base`), less the resolved `margins` and box `edges`, floored at
/// zero (CSS Box Sizing 4 §4.2). `None` when a percentage has no containing block width to
/// resolve against.
pub(crate) fn stretch_lp_width(
    l: &LengthPercentage,
    cbw: Option<f32>,
    edges: f32,
    margins: f32,
) -> Option<f32> {
    let size = content_size(&lp_to_lpa(l), cbw, 0.0, BoxSizing::ContentBox)?;
    Some(non_negative(finite(size - margins - edges)))
}

/// A `calc-size()` as a content-box width (CSS Values 5 §10.5): the basis is the keyword
/// width (with `auto` the available width, or the max-content width in an intrinsic
/// contribution), `content_size` for a `<length-percentage>`, or a nested `calc-size()`. The
/// calculation then resolves with `size` standing for the basis, and percentages against
/// `base` (0 in an intrinsic contribution, CSS Sizing 3 §5.2.1).
fn calc_size_width(
    cs: &lode_css::CalcSize,
    c: Intrinsic,
    avail: Option<f32>,
    base: Option<f32>,
    edges: f32,
    sizing: BoxSizing,
    depth: usize,
) -> Option<f32> {
    if depth > 8 {
        return None;
    }
    let fit = |limit: f32| finite(c.max.min(c.min.max(limit)));
    let basis = match &cs.basis {
        lode_css::CalcSizeBasis::Auto => avail.unwrap_or(c.max),
        lode_css::CalcSizeBasis::MinContent => c.min,
        lode_css::CalcSizeBasis::MaxContent => c.max,
        lode_css::CalcSizeBasis::FitContent => avail.map_or(c.max, fit),
        // The available space already excludes margins and box edges.
        lode_css::CalcSizeBasis::Stretch => avail.map_or(c.max, non_negative),
        // `any` is a definite size: the calculation cannot use `size`.
        lode_css::CalcSizeBasis::Any => 0.0,
        lode_css::CalcSizeBasis::Length(l) => content_size(&lp_to_lpa(l), base, edges, sizing)?,
        lode_css::CalcSizeBasis::CalcSize(inner) => {
            calc_size_width(inner, c, avail, base, edges, sizing, depth + 1)?
        }
    };
    let v = cs.resolve(Some(base.unwrap_or(0.0)), basis)?;
    Some(non_negative(finite(v)))
}

/// A box's `width`, `min-width` and `max-width` as content-box sizes (`None`: `auto` / `none`).
pub(crate) struct WidthSizes {
    pub width: Option<f32>,
    pub min: Option<f32>,
    pub max: Option<f32>,
}

/// Resolves the three width properties, using the keywords of `style.size_keywords` with the
/// content measure `c` (only needed, and only given, when a keyword is set).
pub(crate) fn width_sizes(
    style: &ComputedStyle,
    base: Option<f32>,
    edges: f32,
    avail: Option<f32>,
    c: Option<Intrinsic>,
    margins: f32,
) -> WidthSizes {
    let one = |v: LengthPercentageAuto, kw: &SizeKeyword| match (kw, c) {
        (SizeKeyword::None, _) => content_size(&v, base, edges, style.box_sizing),
        (kw, Some(c)) => keyword_width(kw, c, avail, base, edges, margins, style.box_sizing),
        (_, None) => None,
    };
    let k = &style.size_keywords;
    WidthSizes {
        width: one(style.width.clone(), &k.width),
        min: match (&k.min_width, style.min_width.clone()) {
            (SizeKeyword::None, v) => content_min_size(&v, base, edges, style.box_sizing),
            (kw, v) => one(v, kw),
        },
        max: one(style.max_width.clone(), &k.max_width),
    }
}

/// Content-box (minimum, maximum) from a `min-*` / `max-*` pair: `auto`
/// minimums are 0, `none` maximums unlimited, and percentages (or `calc()`
/// with one) of an unknown `base` are ignored.
pub(crate) fn size_limits(
    style: &ComputedStyle,
    min: LengthPercentageAuto,
    max: LengthPercentageAuto,
    base: Option<f32>,
    edges: f32,
) -> (f32, f32) {
    let lo = content_min_size(&min, base, edges, style.box_sizing).unwrap_or(0.0);
    let hi = content_size(&max, base, edges, style.box_sizing).unwrap_or(MAX_COORD);
    (lo, hi)
}

/// The content width of a box that fills a containing block `cbw` wide (`stretch`).
pub(crate) fn stretch_width(style: &ComputedStyle, cbw: f32) -> f32 {
    let margins = resolve_margin(&style.margin.left, cbw).unwrap_or(0.0)
        + resolve_margin(&style.margin.right, cbw).unwrap_or(0.0);
    non_negative(finite(cbw - margins - horizontal_edges(style, cbw)))
}

/// CSS 2.1 §10.4 / §10.7: the maximum applies first, then the minimum (which
/// wins when the two conflict).
pub(crate) fn clamp_size(v: f32, (lo, hi): (f32, f32)) -> f32 {
    non_negative(v.min(hi).max(lo))
}

/// Horizontal padding plus border of a box (percentages against `cbw`).
pub(crate) fn horizontal_edges(style: &ComputedStyle, cbw: f32) -> f32 {
    resolve_lp(&style.padding.left, cbw)
        + resolve_lp(&style.padding.right, cbw)
        + non_negative(style.border_width.left)
        + non_negative(style.border_width.right)
}

/// CSS 2.1 §10.3.3 for a tentative `width` (`None` is `auto`): the used content
/// width and the resolved left/right margins.
pub(crate) fn solve_width(
    cbw: f32,
    edges: f32,
    width: Option<f32>,
    mut ml: Option<f32>,
    mut mr: Option<f32>,
    rtl: bool,
) -> (f32, f32, f32) {
    let width = match width {
        Some(w) => {
            let used = w + edges + ml.unwrap_or(0.0) + mr.unwrap_or(0.0);
            if used > cbw {
                // Over-wide: auto margins are treated as zero.
                ml = ml.or(Some(0.0));
                mr = mr.or(Some(0.0));
            }
            let remaining = |m: Option<f32>| cbw - w - edges - m.unwrap_or(0.0);
            match (ml, mr) {
                (None, None) => {
                    let half = (cbw - w - edges) / 2.0;
                    ml = Some(half);
                    mr = Some(half);
                }
                (None, Some(_)) => ml = Some(remaining(mr)),
                // Over-constrained: the margin at the end of the line gives way (the right one
                // for `ltr`, the left one for `rtl`, by the containing block's `direction`).
                (Some(_), None) => mr = Some(remaining(ml)),
                (Some(_), Some(_)) if rtl => ml = Some(remaining(mr)),
                (Some(_), Some(_)) => mr = Some(remaining(ml)),
            }
            w
        }
        None => {
            let l = ml.unwrap_or(0.0);
            let r = mr.unwrap_or(0.0);
            let w = finite(cbw - edges - l - r);
            ml = Some(l);
            if w < 0.0 {
                // Width cannot be negative; the end margin absorbs the overflow.
                if rtl {
                    ml = Some(cbw - edges - r);
                } else {
                    mr = Some(cbw - edges - l);
                }
                0.0
            } else {
                mr = Some(r);
                w
            }
        }
    };
    (width, finite(ml.unwrap_or(0.0)), finite(mr.unwrap_or(0.0)))
}

/// Horizontal box model (CSS 2.1 §10.3.3 with the §10.4 min/max constraints): the
/// width is computed as if unconstrained; when it exceeds `max-width` the algorithm
/// runs again with `width: max-width`, and when the result is below `min-width` again
/// with `width: min-width` (so `min-width` wins over `max-width`).
fn horizontal(
    style: &ComputedStyle,
    cb: ContainingBlock,
    flow: Flow,
    (intr, fits): (Option<Intrinsic>, bool),
) -> Horizontal {
    let cbw = cb.width;
    if let Flow::Atomic { width, .. } | Flow::Flex { width, .. } | Flow::Float { width } = flow {
        let pl = resolve_lp(&style.padding.left, cbw);
        let bl = non_negative(style.border_width.left);
        let ml = resolve_margin(&style.margin.left, cbw).unwrap_or(0.0);
        return Horizontal {
            content_x: finite(cb.x + ml + bl + pl),
            width: non_negative(width),
            padding: (pl, resolve_lp(&style.padding.right, cbw)),
            border: (bl, non_negative(style.border_width.right)),
            margin: (ml, resolve_margin(&style.margin.right, cbw).unwrap_or(0.0)),
        };
    }
    if let Flow::Cell { width, .. } = flow {
        let pl = resolve_lp(&style.padding.left, cbw);
        let pr = resolve_lp(&style.padding.right, cbw);
        let bl = non_negative(style.border_width.left);
        let br = non_negative(style.border_width.right);
        // A column narrower than the cell's padding and border (a `table-layout: fixed` column
        // given less than the first-row cells need): the border box stays the column's width and
        // the content box is 0. The padding gives way first, then the borders, each side by the
        // same factor.
        let width = non_negative(width);
        let fit = |room: f32, a: f32, b: f32| {
            let total = a + b;
            if total > room && total > 0.0 {
                let k = non_negative(room) / total;
                (finite(a * k), finite(b * k))
            } else {
                (a, b)
            }
        };
        let (bl, br) = fit(width, bl, br);
        let (pl, pr) = fit(non_negative(width - bl - br), pl, pr);
        return Horizontal {
            content_x: finite(cb.x + bl + pl),
            width: non_negative(width - pl - pr - bl - br),
            padding: (pl, pr),
            border: (bl, br),
            margin: (0.0, 0.0),
        };
    }
    if let Flow::Abs(a) = flow {
        let pl = resolve_lp(&style.padding.left, cbw);
        let bl = non_negative(style.border_width.left);
        return Horizontal {
            content_x: finite(a.x + a.margin_h.0 + bl + pl),
            width: a.width,
            padding: (pl, resolve_lp(&style.padding.right, cbw)),
            border: (bl, non_negative(style.border_width.right)),
            margin: a.margin_h,
        };
    }
    let pl = resolve_lp(&style.padding.left, cbw);
    let pr = resolve_lp(&style.padding.right, cbw);
    let bl = non_negative(style.border_width.left);
    let br = non_negative(style.border_width.right);
    let ml = resolve_margin(&style.margin.left, cbw);
    let mr = resolve_margin(&style.margin.right, cbw);
    let edges = pl + pr + bl + br;
    // `fit-content` fills the space left by the margins (auto ones count 0).
    let avail = non_negative(cbw - edges - ml.unwrap_or(0.0) - mr.unwrap_or(0.0));
    let margins = ml.unwrap_or(0.0) + mr.unwrap_or(0.0);
    let mut sizes = width_sizes(style, Some(cbw), edges, Some(avail), intr, margins);
    // `aspect-ratio` with an auto width and a definite height: the width follows from the ratio
    // (CSS Box Sizing 4 §5.1), also for a block-level box in normal flow.
    if sizes.width.is_none()
        && matches!(flow, Flow::Normal)
        && style.size_keywords.width == SizeKeyword::None
    {
        sizes.width = crate::aspect::atomic_width_from_height(style, cbw, cb.height);
        // CSS Sizing 4 §4.3: on the ratio-dependent axis a non-scrollable
        // normal-flow block keeps its min-content contribution, capped by
        // the definite maximum. An explicit minimum wins as usual.
        if sizes.width.is_some()
            && matches!(style.min_width, LengthPercentageAuto::Auto)
            && style.size_keywords.min_width == SizeKeyword::None
            && !style.overflow_x.is_scrollable()
            && !style.overflow_y.is_scrollable()
            && let Some(measure) = intr
        {
            sizes.min = Some(measure.min.min(sizes.max.unwrap_or(MAX_COORD)));
        }
        if sizes.width.is_none() && fits {
            sizes.width = intr.map(|c| c.max.min(c.min.max(avail)));
        }
    }

    let mut solved = if let Flow::Table { width } = flow {
        // The table algorithm already applied `width`, `min-width` and `max-width`.
        solve_width(cbw, edges, Some(width), ml, mr, cb.rtl)
    } else {
        solve_width(cbw, edges, sizes.width, ml, mr, cb.rtl)
    };
    if !matches!(flow, Flow::Table { .. }) {
        if let Some(max) = sizes.max
            && solved.0 > max
        {
            solved = solve_width(cbw, edges, Some(max), ml, mr, cb.rtl);
        }
        let min = sizes.min.unwrap_or(0.0);
        if solved.0 < min {
            solved = solve_width(cbw, edges, Some(min), ml, mr, cb.rtl);
        }
    }
    let (width, mut l, mut r) = solved;
    // `justify-self` places the box in the room its margins leave, and lets it hang out when there
    // is none (CSS Box Alignment 3 §6.1). An auto margin takes the room first.
    if let Some(align) = in_flow_align(style, cb)
        && let (Some(ml), Some(mr)) = (ml, mr)
    {
        let free = finite(cbw - edges - width - ml - mr);
        let at = self_alignment(Some(align.with_room(free)), false).unwrap_or(0.0);
        let before = free * if cb.rtl { 1.0 - at } else { at };
        (l, r) = (finite(ml + before), finite(mr + free - before));
    } else
    // `<center>` and `align` place a narrower child that has no auto margin. The free space is
    // in the margin that gave way.
    if let (Some(side), Some(ml), Some(mr)) = (style.parent_align, ml, mr) {
        let free = (l - ml).max(r - mr);
        if free > 0.0 {
            let before = match side {
                BlockSide::Left => 0.0,
                BlockSide::Center => free / 2.0,
                BlockSide::Right => free,
            };
            (l, r) = (finite(ml + before), finite(mr + free - before));
        }
    }
    let (ml, mr) = (l, r);
    Horizontal {
        content_x: finite(cb.x + ml + bl + pl),
        width,
        padding: (pl, pr),
        border: (bl, br),
        margin: (ml, mr),
    }
}

/// The bit of a side in the sets of [`BlockLayout::adjoining`].
fn side_bit(side: Float, rtl: bool) -> u8 {
    match float_side(side, rtl) {
        Float::Left => 1,
        _ => 2,
    }
}

/// The sides `clear` clears, as [`side_bit`]s.
fn clear_bits(clear: Clear) -> u8 {
    match clear {
        Clear::None => 0,
        Clear::Left | Clear::InlineStart => 1,
        Clear::Right | Clear::InlineEnd => 2,
        Clear::Both => 3,
    }
}

/// What [`BlockLayout::margins_after`] stopped at.
#[derive(Copy, Clone, Debug, PartialEq)]
enum MarginEnd {
    /// The end of the boxes: the margins after them collapse too.
    Open,
    /// Something that keeps the margins apart.
    Content,
    /// A box that clears a float that waits for the same margins.
    Cleared,
}

/// Whether the in-flow block `child` must not overlap the floats beside it (CSS 2.1 §9.5): it
/// is a block-level replaced element, or it establishes a block formatting context: by its style
/// (see [`establishes_bfc`]), or as a flex container, grid container or table.
pub(crate) fn avoids_floats(child: &BoxNode) -> bool {
    // A float past the cap stays in flow as a plain block (see [`MAX_FLOATS`]).
    child.style.float == Float::None
        && (child.replaced().is_some()
            || establishes_bfc(&child.style)
            || child.style.is_grid_layout()
            || matches!(child.style.display, Display::Flex | Display::Table))
}

/// Shifts the content of `line` vertically by `dy` without moving its box (`rect.y` and
/// `baseline` are handled by the caller).
fn shift_line_content(line: &mut LineBox, dy: f32) {
    for f in &mut line.fragments {
        crate::coords::shift_fragment(f, 0.0, dy);
    }
    for b in &mut line.inline_boxes {
        b.rect.y = finite(b.rect.y + dy);
    }
    for a in &mut line.atomics {
        crate::translate(&mut a.layout, 0.0, dy);
    }
}

/// Trims the first and last formatted lines of a block container for `text-box-trim` (CSS
/// Inline Layout 3 §6): the over edge of the first line is trimmed to the `text-box-edge`
/// metric of the block's root inline box (measured from the baseline), and the under edge of
/// the last line likewise. The text and the baselines move up by the removed space; the
/// block's content top stays where it was, so the content height shrinks by what is trimmed.
/// Out-of-flow static positions follow the trimmed line's top and height.
#[inline(never)]
fn trim_inline_lines<T: TextSystem>(
    text: &T,
    style: &ComputedStyle,
    lines: &mut [LineBox],
    statics: &mut crate::inline::InlineStatics,
    escaped: &mut [crate::inline::Escaped<'_>],
    trim_start: bool,
    trim_end: bool,
) {
    if lines.is_empty() || (!trim_start && !trim_end) {
        return;
    }
    let m = vertical_metrics(text, style);
    // `text-box-edge: auto` uses the `line-fit-edge` of the affected line box, with `leading`
    // read as `text` (CSS Inline Layout 3 §6.3).
    let (over, under) = match style.text_box_edge {
        lode_css::TextBoxEdge::Auto => match style.line_fit_edge {
            lode_css::LineFitEdge::Leading => {
                (lode_css::TextBoxOver::Text, lode_css::TextBoxUnder::Text)
            }
            lode_css::LineFitEdge::Edges { over, under } => (over, under),
        },
        lode_css::TextBoxEdge::Edges { over, under } => (over, under),
    };
    let need_ideographic = matches!(
        over,
        lode_css::TextBoxOver::Ideographic | lode_css::TextBoxOver::IdeographicInk
    ) || matches!(
        under,
        lode_css::TextBoxUnder::Ideographic | lode_css::TextBoxUnder::IdeographicInk
    );
    let (ideo_over, ideo_under, ink_over, ink_under) = if need_ideographic {
        let ((over, under), (ink_over, ink_under)) =
            crate::inline::ideographic_edges(text, style, &m);
        (over, under, ink_over, ink_under)
    } else {
        (m.ascent, m.descent, m.ascent, m.descent)
    };
    let over = match over {
        lode_css::TextBoxOver::Text => m.ascent,
        lode_css::TextBoxOver::Cap => crate::inline::edge_metrics(text, style).1,
        lode_css::TextBoxOver::Ex => crate::inline::edge_metrics(text, style).0,
        lode_css::TextBoxOver::Ideographic => ideo_over,
        lode_css::TextBoxOver::IdeographicInk => ink_over,
    };
    let under = match under {
        lode_css::TextBoxUnder::Text => m.descent,
        lode_css::TextBoxUnder::Alphabetic => 0.0,
        lode_css::TextBoxUnder::Ideographic => ideo_under,
        lode_css::TextBoxUnder::IdeographicInk => ink_under,
    };
    let original: Vec<(f32, f32)> = lines.iter().map(|l| (l.rect.y, l.rect.height)).collect();
    let mut shift = 0.0;
    if trim_start {
        let first = &mut lines[0];
        let above = non_negative(finite(first.baseline - first.rect.y));
        let cut = non_negative(finite(above - over));
        if cut > 0.0 {
            first.baseline = finite(first.baseline - cut);
            first.rect.height = non_negative(finite(first.rect.height - cut));
            shift_line_content(first, -cut);
            for l in &mut lines[1..] {
                crate::coords::shift_lines(std::slice::from_mut(l), 0.0, -cut);
                for a in &mut l.atomics {
                    crate::translate(&mut a.layout, 0.0, -cut);
                }
            }
            shift = cut;
        }
    }
    if trim_end && let Some(last) = lines.last_mut() {
        let below = non_negative(finite(last.rect.y + last.rect.height - last.baseline));
        let cut = non_negative(finite(below - under));
        if cut > 0.0 {
            last.rect.height = non_negative(finite(last.rect.height - cut));
        }
    }
    if shift != 0.0 {
        for (_, r) in &mut statics.containing {
            r.y = finite(r.y - shift);
        }
        for e in escaped {
            e.abs.shift(0.0, -shift);
        }
    }
    // The static positions of out-of-flow boxes on the lines follow the trimmed lines
    // (their markers recorded the line's top and height).
    for p in &mut statics.positions {
        // Lines are stacked top to bottom, so binary-search the first candidate and scan only
        // the few lines that share its top (keeps this O((lines + positions) log lines)).
        let start = original.partition_point(|&(y, _)| y < p.y - 1e-3);
        let found = original[start..]
            .iter()
            .take_while(|&&(y, _)| y <= p.y + 1e-3)
            .take(64)
            .position(|&(_, h)| (p.height - h).abs() <= 1e-2)
            .map(|k| start + k);
        if let Some(i) = found {
            p.y = lines[i].rect.y;
            p.height = lines[i].rect.height;
        }
    }
}

/// Whether `b` may hold an inline line: it has a text, atomic inline or forced line break
/// item, or block children. A cheap conservative check (no recursion, so the work stays linear
/// over the tree) that skips an empty child when trimming propagates to the first or last
/// formatted line.
fn may_have_line(b: &BoxNode) -> bool {
    match &b.content {
        BoxContent::Inline(items) => items.iter().any(|i| {
            matches!(
                i,
                InlineItem::Text { .. } | InlineItem::Atomic(_) | InlineItem::LineBreak(_)
            )
        }),
        BoxContent::Blocks(children) => !children.is_empty(),
    }
}

/// Whether `child` is laid out as a float: a block-level block, flex or grid container with
/// `float` other than `none` (a flex or grid container floats with its shrink-to-fit width,
/// CSS 2.1 §10.3.5, a table with the width of [`BlockLayout::table_width`]). A flex container's
/// items do not float (CSS 2.1 §9.5).
pub(crate) fn is_float(child: &BoxNode) -> bool {
    child.style.float != Float::None
        && !crate::box_gen::is_out_of_flow(&child.style)
        && matches!(
            child.style.display,
            Display::Block
                | Display::FlowRoot
                | Display::ListItem
                | Display::FlowRootListItem
                | Display::Flex
                | Display::Grid
                | Display::GridLanes
                | Display::RunIn
                | Display::Table
        )
}

/// The used content width of the floating block `child` in a containing block `cbw` wide
/// (CSS 2.1 §10.3.5): the declared width or shrink-to-fit `min(max(min-content,
/// available), max-content)`, clamped by `min-width` / `max-width`. Auto horizontal margins
/// are 0. Out of line so its locals stay off the recursive frame.
#[inline(never)]
fn float_width<T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    child: &BoxNode,
    cbw: f32,
    cbh: Option<f32>,
) -> f32 {
    let style = &child.style;
    let edges = horizontal_edges(style, cbw);
    let margins = resolve_margin(&style.margin.left, cbw).unwrap_or(0.0)
        + resolve_margin(&style.margin.right, cbw).unwrap_or(0.0);
    let available = non_negative(cbw - margins - edges);
    let sizes = width_sizes(
        style,
        Some(cbw),
        edges,
        Some(available),
        style
            .size_keywords
            .any()
            .then(|| engine.box_intrinsic(child)),
        margins,
    );
    // A replaced element's width follows the replaced sizing rules (CSS 2.2 §10.3.2).
    if let Some(r) = child.replaced() {
        return crate::replaced::used_size(style, r.natural(style), Some(cbw), cbh).0;
    }
    let limits = (sizes.min.unwrap_or(0.0), sizes.max.unwrap_or(MAX_COORD));
    let definite = sizes
        .width
        .or_else(|| crate::aspect::atomic_width_from_height(style, cbw, cbh));
    let width = match definite {
        Some(w) => w,
        None => {
            let c = engine.box_intrinsic(child);
            c.min.max(available).min(c.max)
        }
    };
    clamp_size(width, limits)
}

/// The state of a block being laid out (see [`BlockLayout::begin_block`]).
struct BlockState<'b> {
    g: Geometry,
    st: Flowed<'b>,
    top_set: CollapsedMargin,
    /// The floats of the surrounding formatting context, set aside while this block's own are used.
    outer: Option<Floats>,
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// The computed style of the box `b`: its position try fallback style while it is laid out
    /// with one (see [`Self::style_overrides`]), else the box's own.
    pub(crate) fn overridden(&self, b: &BoxNode) -> bool {
        let key = b as *const BoxNode as usize;
        self.style_overrides.borrow().iter().any(|(p, _)| *p == key)
    }

    pub(crate) fn style_of(&self, b: &BoxNode) -> SharedStyle {
        let key = b as *const BoxNode as usize;
        if let Some((_, s)) = self
            .style_overrides
            .borrow()
            .iter()
            .rev()
            .find(|(p, _)| *p == key)
        {
            return s.clone();
        }
        b.style.clone()
    }

    /// Lay out small, self-contained runs of normal blocks in local coordinates.
    /// No external float may affect line wrapping and no float may escape from
    /// the subtree. A formatting context cuts off float propagation. Check the
    /// same inputs with and without a cache, before doing any work in the pass.
    /// Keep the scan bounded even for a long chain of nested containers.
    #[inline(never)]
    fn local_container(&self, root: &BoxNode) -> bool {
        use crate::block_cache::{MAX_CONTAINER_BOXES, MAX_CONTAINER_TEXTS};
        let mut left = MAX_CONTAINER_BOXES;
        let mut items_left = MAX_CONTAINER_TEXTS;
        let mut stack = vec![(root, false)];
        while let Some((b, isolated)) = stack.pop() {
            left -= 1;
            let s = &b.style;
            if !b.abs.is_empty()
                || b.inline_relative.is_some()
                || s.writing_mode.is_vertical()
                || s.is_multicol()
                || (s.float != Float::None && !isolated)
                || (!matches!(
                    b.kind,
                    crate::BoxKind::AnonymousBlock | crate::BoxKind::InlineBlock
                ) && !matches!(
                    s.display,
                    Display::Block
                        | Display::FlowRoot
                        | Display::ListItem
                        | Display::FlowRootListItem
                ))
            {
                return false;
            }
            match &b.content {
                BoxContent::Blocks(children) => {
                    if children.len() > left - stack.len() {
                        return false;
                    }
                    let isolated = isolated || establishes_bfc(s);
                    stack.extend(children.iter().map(|child| (child, isolated)));
                }
                BoxContent::Inline(items) => {
                    if items.len() > items_left {
                        return false;
                    }
                    items_left -= items.len();
                    for item in items {
                        match item {
                            InlineItem::Atomic(a) if stack.len() < left => {
                                stack.push((&a.node, true))
                            }
                            InlineItem::Atomic(_) => return false,
                            InlineItem::Open(o) if o.abs.is_some() => return false,
                            _ => {}
                        }
                    }
                }
            }
        }
        true
    }

    /// Lays out `b` whose margin box starts after content ending at `y`, with
    /// `incoming` margins (previous siblings' bottom margins, or the parent's
    /// top margin when they collapse) adjoining its top margin.
    ///
    /// Split into out-of-line steps so that only this thin frame and [`Self::flow_content`] stay on
    /// the stack while the children are laid out: nested boxes cost little stack (see
    /// docs/SECURITY_MODEL.md).
    pub fn layout_block<'b>(
        &self,
        b: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        flow: Flow,
    ) -> Box<BlockResult<'b>> {
        self.layout_block_adjoining(b, cb, y, incoming, flow, Adjoin::default())
    }

    /// [`Self::layout_block`] for a box whose block-start / block-end margin would be adjoining
    /// to its parent's (see [`Adjoin`]; the stretch-fit size treats those margins as zero).
    pub fn layout_block_adjoining<'b>(
        &self,
        b: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        flow: Flow,
        adjoin: Adjoin,
    ) -> Box<BlockResult<'b>> {
        // Each route is out of line: this frame is on the stack once or twice per nesting level,
        // and in a debug build it would hold the locals of every route.
        if matches!(flow, Flow::Normal | Flow::Atomic { .. })
            && let Some(result) = self.layout_in_writing_mode(b, cb, y, incoming, flow)
        {
            return result;
        }
        if matches!(flow, Flow::Normal) {
            // The caches do not know the margins after the box, nor which floats wait for them.
            if self.following.get().is_some() || self.adjoining.get() != 0 {
                return self.block_pass(b, cb, y, incoming, flow, adjoin);
            }
            if self.vertical_depth.get() == 0 && !self.overridden(b) {
                if let Some(leaf) = crate::block_cache::own_frame(self, b) {
                    return self.layout_leaf(b, leaf, cb, y, incoming, adjoin);
                }
                // A mixed inline run is a complete layout unit too. A changed ancestor need not
                // rebreak all unchanged sibling paragraphs.
                let mixed = matches!(&b.content, BoxContent::Inline(items)
                    if items.len() > 1 && items.len() <= crate::box_reuse::MAX_ITEMS);
                if matches!(b.content, BoxContent::Blocks(_)) || mixed {
                    return self.layout_container(b, cb, y, incoming, adjoin);
                }
            }
        }
        let begun = self.begin_subtree(b, cb, y, incoming, flow, adjoin);
        if let Begun::Hit(hit) = begun {
            return hit;
        }
        let result = self.block_pass(b, cb, y, incoming, flow, adjoin);
        self.end_subtree(result, begun)
    }

    /// One layout of `b` with its margin box after content ending at `y` (see
    /// [`Self::layout_block_adjoining`]).
    #[inline(never)]
    fn block_pass<'b>(
        &self,
        b: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        flow: Flow,
        adjoin: Adjoin,
    ) -> Box<BlockResult<'b>> {
        let mut state = self.begin_block(b, cb, y, incoming, flow, adjoin);
        self.flow_content(b, &mut state, y);
        self.finish_and_position(b, state, y)
    }

    /// `b` in normal flow laid out in an orthogonal or vertical writing mode, when it is one.
    #[inline(never)]
    fn layout_in_writing_mode<'b>(
        &self,
        b: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        flow: Flow,
    ) -> Option<Box<BlockResult<'b>>> {
        if matches!(flow, Flow::Normal)
            && let Some(mode) = self.vertical_mode.get()
            && matches!(b.extra.as_deref(), Some(BoxExtra::Orthogonal))
            && let Some(result) = self.layout_orthogonal(b, mode, cb, y, incoming)
        {
            return Some(result);
        }
        if self.style_of(b).writing_mode.is_vertical() {
            return self.layout_vertical(b, cb, y, incoming, flow);
        }
        None
    }

    /// The text block `b` in normal flow, from the block cache when it has one (`leaf`).
    #[inline(never)]
    fn layout_leaf<'b>(
        &self,
        b: &'b BoxNode,
        leaf: crate::block_cache::Leaf<'_>,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        adjoin: Adjoin,
    ) -> Box<BlockResult<'b>> {
        let local = || self.block_pass(b, cb, 0.0, incoming, Flow::Normal, adjoin);
        match self.cache.and_then(|cache| cache.blocks.as_ref()) {
            Some(blocks) => {
                let placement = crate::block_cache::Placement {
                    cb,
                    incoming,
                    adjoin,
                };
                crate::block_cache::layout(self, blocks, b, leaf, placement, y, local)
            }
            None => {
                let mut result = local();
                crate::block_cache::place(&mut result, y);
                result
            }
        }
    }

    /// The block container `b` in normal flow, from the block cache when it has one.
    #[inline(never)]
    fn layout_container<'b>(
        &self,
        b: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        adjoin: Adjoin,
    ) -> Box<BlockResult<'b>> {
        let pass = |y: f32| self.block_pass(b, cb, y, incoming, Flow::Normal, adjoin);
        // The parent has already narrowed the containing block and applied
        // clearance. Isolate a formatting context's floats before the lookup,
        // just as begin_block does on a miss. Ordinary blocks still see every
        // incoming float and require a matching float snapshot.
        let outer = (establishes_bfc(&b.style) && !self.floats.borrow().is_empty())
            .then(|| self.floats.take());
        let plain = crate::block_cache::container_root(self, b);
        let cache = self.cache.and_then(|cache| cache.blocks.as_ref());
        let result = if plain || (b.node.is_some() && b.kind == crate::BoxKind::Block) {
            let placement = crate::block_cache::Placement {
                cb,
                incoming,
                adjoin,
            };
            // Exact entries (including mixed text, generated runs and
            // decorated containers) may also move. Use identical arithmetic
            // on cold and warm passes. Incoming floats key document space.
            let local = y != 0.0 && self.floats.borrow().is_empty() && self.local_container(b);
            let origin = if local { 0.0 } else { y };
            let mut result = match cache {
                Some(_) if !plain && self.marked(b) => {
                    match self.begin_subtree(b, cb, origin, incoming, Flow::Normal, adjoin) {
                        Begun::Hit(hit) => hit,
                        begun => self.end_subtree(pass(origin), begun),
                    }
                }
                Some(blocks) => {
                    // The block cache takes only what is plain all the way down.
                    match self.begin_subtree(b, cb, origin, incoming, Flow::Normal, adjoin) {
                        Begun::Hit(hit) => hit,
                        begun => {
                            let result = crate::block_cache::container(
                                self,
                                blocks,
                                b,
                                placement,
                                origin,
                                || pass(origin),
                            );
                            if b.node.is_some_and(|n| blocks.borrow().has_container(n)) {
                                self.leave_subtree(begun);
                                result
                            } else {
                                self.end_subtree(result, begun)
                            }
                        }
                    }
                }
                None => pass(origin),
            };
            if local {
                crate::block_cache::place(&mut result, y);
            }
            result
        } else {
            pass(y)
        };
        if let Some(floats) = outer {
            self.floats.replace(floats);
        }
        result
    }

    /// The geometry and flow state of `b`, boxed: the state lives across the recursive layout of
    /// the content, and boxed it costs [`Self::layout_block`] one pointer of stack instead of
    /// several hundred bytes per nesting level.
    #[inline(never)]
    fn begin_block<'b>(
        &self,
        b: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        flow: Flow,
        adjoin: Adjoin,
    ) -> Box<BlockState<'b>> {
        self.block_layouts.set(self.block_layouts.get() + 1);
        self.blocks_begun.set(self.blocks_begun.get() + 1);
        if self.grid_measure_depth.get() >= 2 {
            self.grid_measure_work
                .set(self.grid_measure_work.get().saturating_sub(1));
        }
        // Only block-level boxes in normal flow take their width from the style, so only they
        // need the content measure for a keyword (memoized, see `content_intrinsic`).
        let st = self.style_of(b);
        let ratio_min = st.aspect_ratio.is_some()
            && matches!(st.width, LengthPercentageAuto::Auto)
            && matches!(st.min_width, LengthPercentageAuto::Auto)
            && !matches!(st.height, LengthPercentageAuto::Auto)
            && !st.overflow_x.is_scrollable()
            && !st.overflow_y.is_scrollable();
        let fits = matches!(flow, Flow::Normal) && self.fits_content(b, cb);
        let intr = if ratio_min && matches!(flow, Flow::Normal) {
            // The cached width includes the ratio itself. Measure this box
            // without transfer, retaining normal caching on its descendants.
            Some(self.measure_intrinsic(b, false))
        } else {
            ((st.size_keywords.any() || fits) && matches!(flow, Flow::Normal | Flow::Root))
                .then(|| self.content_intrinsic(b))
        };
        // A replaced block-level box in normal flow takes its width from the replaced sizing
        // rules (CSS 2.2 §10.3.4) and then the margin rules of §10.3.3, which the table flow
        // runs for a decided width (auto margins centre the box).
        let replaced = b.replaced().map(|r| r.natural(&self.style_of(b)));
        let flow = match (replaced, flow) {
            (Some(nat), Flow::Normal) => Flow::Table {
                width: crate::replaced::used_size(
                    &self.style_of(b),
                    nat,
                    Some(cb.width),
                    cb.height,
                )
                .0,
            },
            (_, f) => f,
        };
        let mut g = geometry(
            &self.style_of(b),
            cb,
            flow,
            (intr, fits),
            adjoin,
            replaced.is_some(),
        );
        // `html` and `body` fill the window in quirks mode.
        if g.specified_height.is_none() && matches!(flow, Flow::Normal | Flow::Root) {
            match self.quirky_box(b) {
                Some(QuirkyBox::Html) => {
                    let fill = self.percent_base(b, &g).unwrap_or(0.0);
                    g.min_h = g.min_h.max(fill);
                }
                Some(QuirkyBox::Body) => g.fills = body_fills(&self.style_of(b)),
                _ => {}
            }
        }
        if g.specified_height.is_none()
            && let Some((_, Some(height))) = self.text_control_size(b)
        {
            g.specified_height = Some(g.clamp_h(height));
        }
        // The hidden details content follows the summary even when it
        // contributes no height. Its boundary keeps the summary's bottom
        // margin inside the closed disclosure. The top may still collapse.
        if b.node.is_some_and(|id| {
            self.doc.is_details(id)
                && self
                    .doc
                    .element(id)
                    .is_some_and(|el| el.attr("open").is_none())
        }) {
            g.separated_bottom = true;
        }
        if let Some(nat) = replaced {
            self.replaced_height(&self.style_of(b), nat, cb, flow, &mut g);
        }
        let quirky = self.style_of(b).quirky_margins;
        let mut top_set = incoming.join_quirky(g.mt, quirky.0);
        let quirky_box = self.quirky_box(b);
        if quirky_box == Some(QuirkyBox::Body) {
            top_set.quirky_start = true;
        }
        let mut st = Flowed::new(&g, y, top_set);
        // The set is empty unless a border or padding is between.
        if quirky_box == Some(QuirkyBox::Cell) || quirky_box == Some(QuirkyBox::Body) {
            st.pending.quirky_start = true;
        }
        if g.separated_top {
            self.adjoining.set(0);
        }
        st.following = self
            .following
            .take()
            .filter(|_| !g.separated_top && !g.separated_bottom)
            .map(|set| set.join_quirky(g.mb, quirky.1));
        // A block formatting context has floats of its own (and contains those of its content).
        let outer = g.bfc.then(|| self.floats.take());
        Box::new(BlockState {
            g,
            st,
            top_set,
            outer,
        })
    }

    /// Keep positioning temporaries out of the recursive in-flow path. Conversely,
    /// end_block must unwind before we recurse into positioned descendants so the
    /// frames used to construct a LayoutBox are never retained at each level.
    #[inline(never)]
    fn finish_and_position<'b>(
        &self,
        b: &'b BoxNode,
        state: Box<BlockState<'b>>,
        y: f32,
    ) -> Box<BlockResult<'b>> {
        let (claims, takes_fixed) = (state.g.claims, state.g.takes_fixed);
        let mut result = self.end_block(b, state, y);
        if claims && !result.abs.is_empty() {
            let cb = result.layout.dimensions.padding_box();
            result.abs = self.claim(
                std::mem::take(&mut result.abs),
                cb,
                b.node,
                ClaimTarget::Box(&mut result.layout),
                takes_fixed,
            );
        }
        result
    }

    /// Closes the block `b` laid out into `state` (see [`Self::begin_block`]).
    #[inline(never)]
    fn end_block<'b>(
        &self,
        b: &'b BoxNode,
        state: Box<BlockState<'b>>,
        y: f32,
    ) -> Box<BlockResult<'b>> {
        let BlockState { g, st, outer, .. } = *state;
        let mut floats_bottom = None;
        if let Some(outer) = outer {
            // The floats of this formatting context: captured before the surrounding ones return.
            floats_bottom = self.floats.borrow().lowest_bottom();
            self.floats.replace(outer);
        }
        Box::new(self.close_block(b, &g, y, st, floats_bottom))
    }

    /// The content height of a replaced box (CSS 2.2 §10.6.2). A height decided by the flex or
    /// absolute-positioning algorithm stays; otherwise it follows from the used width.
    #[inline(never)]
    fn replaced_height(
        &self,
        style: &ComputedStyle,
        natural: Option<crate::replaced::Natural>,
        cb: ContainingBlock,
        flow: Flow,
        g: &mut Geometry,
    ) {
        let h = match flow {
            Flow::Flex {
                height: Some(_), ..
            } => return,
            Flow::Abs(a) if a.height.is_some() => return,
            // The width was decided by the algorithm of the flow (stretch, shrink-to-fit, ...).
            Flow::Flex { width, .. } | Flow::Float { width } | Flow::Atomic { width, .. } => {
                crate::replaced::height_for_width(style, natural, width, Some(cb.width), cb.height)
            }
            Flow::Abs(a) => crate::replaced::height_for_width(
                style,
                natural,
                a.width,
                Some(cb.width),
                cb.height,
            ),
            _ => crate::replaced::used_size(style, natural, Some(cb.width), cb.height).1,
        };
        g.specified_height = Some(g.clamp_h(h));
        g.table_height = g.specified_height;
    }

    /// Lays out the grid of the table `b` into `st` (a separate step so that nested tables do not
    /// pay for the frame of [`Self::flow_content`]).
    #[inline(never)]
    fn flow_table<'b>(
        &self,
        b: &'b BoxNode,
        boxes: &'b [BoxNode],
        g: &mut Geometry,
        y: f32,
        st: &mut Flowed<'b>,
    ) {
        let start = st.content_y.unwrap_or(y);
        st.record_abs(b, g, usize::MAX, start);
        let out = self.layout_table(
            b,
            boxes,
            TableArea {
                outer: lode_css::Edges {
                    left: g.h.padding.0 + g.h.border.0,
                    right: g.h.padding.1 + g.h.border.1,
                    top: g.pt + g.bt,
                    bottom: g.pb + g.bb,
                },
                x: g.h.content_x,
                y: start,
                width: g.h.width,
                height: g.table_height,
            },
        );
        // Collapsed columns (`visibility: collapse`) make the table narrower.
        g.h.width = non_negative(finite(g.h.width - out.narrow));
        st.abs.extend(out.abs);
        st.children = out.children;
        st.first_baseline = out.first_baseline;
        st.baseline = out.first_baseline;
        st.last_baseline = out.last_baseline;
        st.content_y = Some(start);
        st.cursor = finite(start + out.height);
        st.pending = CollapsedMargin::default();
        // A table is never collapsed through: its height is final.
        st.has_content = true;
    }

    /// Lays out the content of `b` (a table, flex items, block children or lines) into the state.
    /// Only picks the step: each one is out of line so that its locals stay off the recursive
    /// frame.
    #[inline(never)]
    fn flow_content<'b>(&self, b: &'b BoxNode, state: &mut BlockState<'b>, y: f32) {
        if self.flow_math(b, state, y) {
            return;
        }
        let BlockState { g, st, top_set, .. } = state;
        let top_set = *top_set;
        match &b.content {
            BoxContent::Blocks(boxes) if g.is_table => self.flow_table(b, boxes, g, y, st),
            BoxContent::Blocks(boxes) if g.is_grid => self.flow_grid(b, boxes, g, y, st),
            BoxContent::Blocks(boxes) if g.is_flex => self.flow_flex(b, boxes, g, y, st),
            _ if self.style_of(b).is_multicol() && !g.is_table => {
                self.flow_multicol(b, g, y, top_set, st)
            }
            BoxContent::Blocks(boxes) => self.flow_blocks(b, boxes, g, st),
            BoxContent::Inline(items) => self.flow_inline(b, items, g, y, top_set, st),
        }
    }

    /// Lays out a MathML box (MathML Core §3.2, §3.3), returning whether `b` is one. Kept out
    /// of line so the recursive [`Self::flow_content`] frame stays small.
    #[inline(never)]
    fn flow_math<'b>(&self, b: &'b BoxNode, state: &mut BlockState<'b>, y: f32) -> bool {
        let Some(BoxExtra::Math(role)) = b.extra.as_deref() else {
            return false;
        };
        let BlockState { g, st, top_set, .. } = state;
        let top_set = *top_set;
        match (role, &b.content) {
            (crate::mathml::MathRole::Space, _) => {
                self.flow_math_space(b, g, y, top_set, st);
            }
            (_, BoxContent::Inline(items)) => {
                self.flow_inline(b, items, g, y, top_set, st);
            }
            (_, BoxContent::Blocks(boxes)) => {
                self.flow_math_row(b, boxes, g, y, top_set, st);
            }
        }
        true
    }

    /// An `mspace` element (MathML Core §3.2.5): no content, CSS width/height from the
    /// element's attributes (presentational hints) and the requested line-ascent.
    #[inline(never)]
    fn flow_math_space<'b>(
        &self,
        b: &'b BoxNode,
        g: &Geometry,
        y: f32,
        top_set: CollapsedMargin,
        st: &mut Flowed<'b>,
    ) {
        let start = st
            .content_y
            .unwrap_or_else(|| finite(y + top_set.resolve()));
        let ascent = non_negative(finite(self.style_of(b).math_space_ascent));
        let baseline = Some(finite(start + ascent));
        st.content_y = Some(start);
        st.cursor = start;
        st.pending = CollapsedMargin::default();
        st.has_content = true;
        st.baseline = baseline;
        st.first_baseline = baseline;
        st.last_baseline = baseline;
        st.record_abs(b, g, usize::MAX, start);
    }

    /// The MathML `mrow` layout algorithm (MathML Core §3.3.1.2) and the row fallback for the
    /// MathML elements whose own algorithm is not implemented yet. Children are laid out as
    /// boxes with their MathML preferred widths (or CSS widths) and placed side by side with
    /// their alphabetic baselines aligned. The content box is as wide as the box's CSS width,
    /// or the sum of the children when `auto`; for a block-level `math` element the math content
    /// is centered in it (MathML Core §2.1.1).
    #[inline(never)]
    fn flow_math_row<'b>(
        &self,
        b: &'b BoxNode,
        boxes: &'b [BoxNode],
        g: &Geometry,
        y: f32,
        top_set: CollapsedMargin,
        st: &mut Flowed<'b>,
    ) {
        struct Pending<'b> {
            r: Box<BlockResult<'b>>,
            ascent: f32,
            descent: f32,
            outer: f32,
        }
        let start = st
            .content_y
            .unwrap_or_else(|| finite(y + top_set.resolve()));
        let style = self.style_of(b);
        let rtl = style.direction == lode_css::Direction::Rtl;
        let cb_height = self.percent_base(b, g);
        let cb = ContainingBlock {
            x: 0.0,
            width: g.h.width,
            height: cb_height,
            rtl,
            justify_items: style.justify_items,
            trim_start: false,
            trim_end: false,
        };
        let mut pending: Vec<Pending<'b>> = Vec::with_capacity(boxes.len());
        for child in boxes {
            let width = self.math_used_width(child, g.h.width);
            let r = self.layout_block(
                child,
                cb,
                0.0,
                CollapsedMargin::default(),
                Flow::Atomic {
                    width,
                    claims: false,
                },
            );
            let m = r.layout.dimensions.margin_box();
            let baseline = r
                .first_baseline
                .or(r.baseline)
                .unwrap_or_else(|| finite(m.y + m.height));
            let ascent = finite(baseline - m.y);
            let descent = finite(m.y + m.height - baseline);
            pending.push(Pending {
                r,
                ascent,
                descent,
                outer: non_negative(m.width),
            });
        }
        let mut total = 0.0f32;
        let mut row_ascent = 0.0f32;
        let mut row_descent = 0.0f32;
        for p in &pending {
            total = finite(total + p.outer);
            row_ascent = finite(row_ascent.max(p.ascent));
            row_descent = finite(row_descent.max(p.descent));
        }
        let is_math_root = b
            .node
            .and_then(|n| self.doc.element(n))
            .is_some_and(|e| e.name == "math");
        let centered = is_math_root && style.display == Display::BlockMath;
        let box_width = g.h.width;
        let base_x = if centered {
            finite(g.h.content_x + (box_width - total) * 0.5)
        } else if rtl {
            finite(g.h.content_x + box_width - total)
        } else {
            g.h.content_x
        };
        let mut cum = 0.0f32;
        for p in pending {
            let Pending {
                r, ascent, outer, ..
            } = p;
            let mut r = *r;
            let off = if rtl {
                finite(total - (cum + outer))
            } else {
                cum
            };
            let target_x = finite(base_x + off);
            let target_y = finite(start + row_ascent - ascent);
            let m = r.layout.dimensions.margin_box();
            let (dx, dy) = (finite(target_x - m.x), finite(target_y - m.y));
            if dx != 0.0 || dy != 0.0 {
                crate::translate(&mut r.layout, dx, dy);
                for a in &mut r.abs {
                    a.shift(dx, dy);
                }
            }
            st.abs.extend(r.abs);
            st.children.push(r.layout);
            cum = finite(cum + outer);
        }
        st.record_abs(b, g, usize::MAX, start);
        let baseline = Some(finite(start + row_ascent));
        st.content_y = Some(start);
        st.cursor = finite(start + row_ascent + row_descent);
        st.pending = CollapsedMargin::default();
        st.has_content = true;
        st.baseline = baseline;
        st.first_baseline = baseline;
        st.last_baseline = baseline;
    }

    /// The grid items of `b`.
    #[inline(never)]
    fn flow_grid<'b>(
        &self,
        b: &'b BoxNode,
        boxes: &'b [BoxNode],
        g: &Geometry,
        y: f32,
        st: &mut Flowed<'b>,
    ) {
        let start = st.content_y.unwrap_or(y);
        let first_abs = st.abs.len();
        st.record_abs(b, g, usize::MAX, start);
        let out = self.layout_grid(
            b,
            boxes,
            FlexArea {
                x: g.h.content_x,
                y: start,
                width: g.h.width,
                height: g.specified_height,
                min_height: g.min_h,
                max_height: g.max_h,
            },
        );
        self.take_grid(b, g, st, start, first_abs, out);
    }

    /// Takes the grid layout `out` of `b` into `st` and aligns its out-of-flow children (see
    /// [`Self::flow_grid`]). Out of line: its locals stay off the recursive frame.
    #[inline(never)]
    fn take_grid<'b>(
        &self,
        b: &'b BoxNode,
        g: &Geometry,
        st: &mut Flowed<'b>,
        start: f32,
        first_abs: usize,
        out: crate::flex::FlexOutput<'b>,
    ) {
        st.tracks = out.tracks;
        let content = Rect {
            x: g.h.content_x,
            y: start,
            width: g.h.width,
            height: out.height,
        };
        for (i, a) in st.abs[first_abs..].iter_mut().enumerate() {
            let s = &b.abs[i].node.style;
            // The static position rectangle is the content box (CSS Grid 1 §9.2, CSS Box
            // Alignment 3 §6.4); a right-to-left container keeps the start edge.
            let mut x = if self.style_of(b).direction == lode_css::Direction::Rtl {
                0.0
            } else {
                let own = s.justify_self.unwrap_or(self.style_of(b).justify_items);
                let rtl = s.direction == lode_css::Direction::Rtl;
                StaticAlign::fraction(own.in_direction(rtl, false))
            };
            let mut y = StaticAlign::fraction(s.align_self.unwrap_or(self.style_of(b).align_items));
            // A `grid-lanes` container puts its out-of-flow children at the start of its
            // placement direction (CSS Grid 3 §abspos), which `track-reverse` runs from the
            // end of the lanes axis: the block axis in row lanes, the inline axis in column
            // lanes (an `rtl` container keeps the left edge, which is also the inline end).
            if self.style_of(b).grid_lanes_direction.track_reverse {
                if self.style_of(b).is_row_lanes() {
                    y = 1.0 - y;
                } else if self.style_of(b).is_column_lanes()
                    && self.style_of(b).direction != lode_css::Direction::Rtl
                {
                    x = 1.0 - x;
                }
            }
            a.aligned(StaticAlign {
                rect: content,
                x,
                y,
            });
            if g.claims {
                // The grid container is the containing block of its own out-of-flow children,
                // which sit in the grid area their placement names.
                if let Some(area) = out.abs_areas.get(i) {
                    a.set_area(*area);
                }
            }
        }
        st.abs.extend(out.abs);
        st.children = out.children;
        st.first_baseline = out.first_baseline;
        st.baseline = out.first_baseline;
        st.last_baseline = out.last_baseline;
        st.content_y = Some(start);
        st.cursor = finite(start + out.height);
        st.pending = CollapsedMargin::default();
        st.has_content = true;
    }

    /// The flex items of `b`.
    #[inline(never)]
    fn flow_flex<'b>(
        &self,
        b: &'b BoxNode,
        boxes: &'b [BoxNode],
        g: &Geometry,
        y: f32,
        st: &mut Flowed<'b>,
    ) {
        let start = st.content_y.unwrap_or(y);
        let first_abs = st.abs.len();
        st.record_abs(b, g, usize::MAX, start);
        let out = self.layout_flex(
            b,
            boxes,
            FlexArea {
                x: g.h.content_x,
                y: start,
                width: g.h.width,
                height: g.specified_height,
                min_height: g.min_h,
                max_height: g.max_h,
            },
        );
        // The out-of-flow children are placed as the sole flex item (Flexbox §4.1).
        let rect = Rect {
            x: g.h.content_x,
            y: start,
            width: g.h.width,
            height: out.height,
        };
        for a in st.abs.iter_mut().skip(first_abs) {
            let (x, y) = crate::flex::static_fractions(&self.style_of(b), &a.node().style);
            a.aligned(StaticAlign { rect, x, y });
        }
        st.abs.extend(out.abs);
        st.children = out.children;
        st.first_baseline = out.first_baseline;
        st.baseline = out.first_baseline;
        st.last_baseline = out.last_baseline;
        st.content_y = Some(start);
        st.cursor = finite(start + out.height);
        st.pending = CollapsedMargin::default();
        // The container is never collapsed through: its height is final.
        st.has_content = true;
    }

    /// The content of the multicol container `b`: laid out as one column of the used column
    /// width, then distributed over the columns (see [`crate::multicol`]).
    #[inline(never)]
    fn flow_multicol<'b>(
        &self,
        b: &'b BoxNode,
        g: &Geometry,
        y: f32,
        top_set: CollapsedMargin,
        st: &mut Flowed<'b>,
    ) {
        let __s = self.style_of(b);
        let style = &*__s;
        let gap = match &style.column_gap {
            lode_css::Gap::Normal => non_negative(finite(style.font_size)),
            lode_css::Gap::Size(lp) => non_negative(resolve_lp(lp, g.h.width)),
        };
        let columns = crate::multicol::resolve_columns(
            g.h.width,
            style.column_count,
            style.column_width,
            gap,
        );
        let mut one = g.clone();
        one.h.width = columns.width;
        if let BoxContent::Blocks(boxes) = &b.content
            && boxes.iter().any(crate::multicol::is_spanner)
        {
            self.flow_multicol_spans(b, boxes, (g, &one), (columns, gap), st);
            return;
        }
        match &b.content {
            BoxContent::Blocks(boxes) => self.flow_blocks(b, boxes, &one, st),
            BoxContent::Inline(items) => self.flow_inline(b, items, &one, y, top_set, st),
        }
        let Some(top) = st.content_y else {
            return;
        };
        if st.children.is_empty() && st.lines.is_empty() {
            return;
        }
        let out = crate::multicol::layout_columns(
            style,
            crate::multicol::Input {
                children: std::mem::take(&mut st.children),
                lines: std::mem::take(&mut st.lines),
                x: g.h.content_x,
                top,
                bottom: st.cursor,
                columns,
                gap,
                height: g.specified_height.or(g.max_h),
                always_balance: false,
            },
        );
        // The floats moved with the content; the height of the columns has them.
        self.floats.replace(Floats::default());
        st.children = out.children;
        st.cursor = finite(top + out.height);
        // The margin after the last content is truncated, and the box is never collapsed through.
        st.pending = CollapsedMargin::default();
        st.has_content = true;
    }

    /// A multicol container with `column-span: all` children: the children before, between and
    /// after the (at most [`crate::multicol::MAX_SPANNERS`]) spanners are each laid out in
    /// columns and balanced on their own (`height` does not apply to them), and each spanner is
    /// laid out at the full content width between them.
    #[inline(never)]
    fn flow_multicol_spans<'b>(
        &self,
        b: &'b BoxNode,
        boxes: &'b [BoxNode],
        (g, one): (&Geometry, &Geometry),
        (columns, gap): (crate::multicol::Columns, f32),
        st: &mut Flowed<'b>,
    ) {
        let spanners: Vec<usize> = (0..boxes.len())
            .filter(|&i| crate::multicol::is_spanner(&boxes[i]))
            .take(crate::multicol::MAX_SPANNERS)
            .collect();
        let mut start = 0;
        for end in spanners.iter().copied().chain([boxes.len()]) {
            if start < end {
                let outer_top = st.content_y.take();
                let seg_start = st.cursor;
                let mark = st.children.len();
                self.flow_blocks_range(b, boxes, start..end, one, st);
                // An empty segment (only floats) takes no content line, but its floats still
                // make a column of their own.
                let seg_top = st.content_y.take();
                st.content_y = outer_top.or(seg_top);
                let children = st.children.split_off(mark);
                if let Some(top) = seg_top.or_else(|| (!children.is_empty()).then_some(seg_start))
                    && !children.is_empty()
                {
                    let out = crate::multicol::layout_columns(
                        &self.style_of(b),
                        crate::multicol::Input {
                            children,
                            lines: Default::default(),
                            x: g.h.content_x,
                            top,
                            bottom: st.cursor,
                            columns,
                            gap,
                            height: None,
                            // The content right before a spanner is always balanced.
                            always_balance: end < boxes.len(),
                        },
                    );
                    self.floats.replace(Floats::default());
                    st.children.extend(out.children);
                    st.cursor = finite(top + out.height);
                    // The margin after the last column content is truncated.
                    st.pending = CollapsedMargin::default();
                    st.has_content = true;
                } else {
                    st.children.extend(children);
                }
            }
            if end < boxes.len() {
                self.flow_blocks_range(b, boxes, end..end + 1, g, st);
            }
            start = end + 1;
        }
        st.has_content = true;
    }

    /// The block-level children of `b`.
    ///
    /// Floats and `clear` use the floats of the block formatting context ([`Self::floats`]), so
    /// they see those of the ancestors this box shares it with. A child that establishes a block
    /// formatting context of its own is narrowed to fit beside them ([`Self::avoid_floats`]).
    ///
    /// A float among text is part of its lines (see [`Self::flow_inline`]). In a vertical writing
    /// mode, and past the floats that one block takes in its lines, the text before the float is an
    /// anonymous block box instead (see `box_gen`): the float is placed beside the last line of
    /// that text when it fits on it. It is then laid out ahead, registered at the top of the line,
    /// and the text laid out again so that the line is shortened around it, at most
    /// [`MAX_FLOAT_RELAYOUTS`] times per layout pass; otherwise (and when it does not fit on the
    /// line) it is placed below the text, at the flow position, and the text after it starts on a
    /// new line.
    #[inline(never)]
    fn flow_blocks<'b>(
        &self,
        b: &'b BoxNode,
        boxes: &'b [BoxNode],
        g: &Geometry,
        st: &mut Flowed<'b>,
    ) {
        self.flow_blocks_range(b, boxes, 0..boxes.len(), g, st);
    }

    /// [`Self::flow_blocks`] for the children `range` of `boxes` only (the segments of a multicol
    /// container around its spanners). Pending absolute boxes anchored after the range are left
    /// for the next call; the last range records the rest.
    #[inline(never)]
    fn flow_blocks_range<'b>(
        &self,
        b: &'b BoxNode,
        boxes: &'b [BoxNode],
        range: std::ops::Range<usize>,
        g: &Geometry,
        st: &mut Flowed<'b>,
    ) {
        let last_range = range.end >= boxes.len();
        // One box per child: growing the vector would move the (large) boxes again and again.
        st.children
            .reserve(range.end.min(boxes.len()).saturating_sub(range.start));
        let child_cb = ContainingBlock {
            x: g.h.content_x,
            width: g.h.width,
            height: self.percent_base(b, g),
            rtl: self.style_of(b).direction == lode_css::Direction::Rtl,
            justify_items: self.style_of(b).justify_items,
            trim_start: false,
            trim_end: false,
        };
        // The last in-flow child that may hold the block's last formatted line, for `text-box-
        // trim: trim-end` (an empty last child is skipped; later empty siblings in the loop
        // take no line and do not get the trim).
        let last_flow = (range.start..range.end)
            .rev()
            .find(|&i| !is_float(&boxes[i]) && may_have_line(&boxes[i]));
        let mut trim_start = g.trim_start;
        // A float laid out ahead of its turn, with the index of its box.
        let mut ready: Option<(usize, Box<BlockResult<'b>>)> = None;
        // Only the child's placement, its result (boxed) and the loop state stay in this frame
        // while the child is laid out: the steps around the recursive call are out of line.
        for i in range.start..range.end.min(boxes.len()) {
            let child = &boxes[i];
            st.record_abs(b, g, i, finite(st.cursor + st.pending.resolve()));
            if is_float(child) && self.floats.borrow().len() < MAX_FLOATS {
                self.flow_float_child(boxes, i, child_cb, &mut ready, st);
                continue;
            }
            let trim = (trim_start, g.trim_end && last_flow == Some(i));
            let place = self.place_child(boxes, i, child_cb, g, trim, st);
            let r = self.layout_block_adjoining(
                child,
                place.cb,
                place.y,
                place.incoming,
                place.flow,
                place.adjoin,
            );
            if self.finish_child(r, boxes, i, child_cb, place, &mut ready, st) {
                trim_start = false;
            }
        }
        if last_range {
            st.record_abs(b, g, usize::MAX, finite(st.cursor + st.pending.resolve()));
        }
    }

    /// The float `child`, box `i` of [`Self::flow_blocks_range`]: its clearance, then placed by
    /// [`Self::flow_float`] (with the result in `ready` when it was laid out ahead of its turn).
    #[inline(never)]
    fn flow_float_child<'b>(
        &self,
        boxes: &'b [BoxNode],
        i: usize,
        child_cb: ContainingBlock,
        ready: &mut Option<(usize, Box<BlockResult<'b>>)>,
        st: &mut Flowed<'b>,
    ) {
        let child = &boxes[i];
        // Before the first content of its parent, the parent itself is still to be moved down by
        // the margins that follow: the float goes to the top it then has.
        let mut above = st.pending;
        let mut adjoining = 0;
        if st.content_y.is_none() {
            adjoining = self.adjoining.get() | side_bit(child.style.float, child_cb.rtl);
            let after = self.margins_after(boxes, i + 1, child_cb, &mut { adjoining });
            above = above.join_set(st.margins_with(after));
        }
        let top = finite(st.cursor + above.resolve());
        // A float's margins do not collapse with the preceding ones in flow, and its margin edge
        // is what goes below the floats it clears (CSS 2.1 §9.5.2, rule 10).
        let clearance = self.clearance_at(child, top, child_cb.rtl);
        let early = match ready.take() {
            Some((j, r)) if j == i => Some(r),
            _ => None,
        };
        self.flow_float(child, child_cb, finite(top + clearance), early, st);
        self.adjoining.set(adjoining);
    }

    /// The margins of `boxes[from..]` that collapse with one above them all, up to the first
    /// content, border, padding or clearance (CSS 2.1 §8.3.1), and what that was. Looks into
    /// nested boxes, at [`MAX_MARGINS_AHEAD`] boxes at most; percentages resolve against `cb`.
    /// `adjoining`: see [`Self::adjoining`]; the sides of the floats met are added to it.
    #[inline(never)]
    fn margins_after(
        &self,
        boxes: &[BoxNode],
        from: usize,
        cb: ContainingBlock,
        adjoining: &mut u8,
    ) -> (CollapsedMargin, MarginEnd) {
        let cbw = cb.width;
        let mut set = CollapsedMargin::default();
        let (mut left, mut floats) = (MAX_MARGINS_AHEAD, MAX_FLOATS);
        // The boxes left to look at and the margin below them: `None` when the bottom of their
        // parent keeps the margins apart.
        // It is a margin and whether that is quirky.
        type Below = Option<(f32, bool)>;
        let mut stack: Vec<(&[BoxNode], Below)> = vec![(&boxes[from.min(boxes.len())..], None)];
        while let Some((list, below)) = stack.pop() {
            let Some((child, rest)) = list.split_first() else {
                if stack.is_empty() {
                    return (set, MarginEnd::Open);
                }
                let Some(below) = below else { break };
                set = set.join_quirky(below.0, below.1);
                continue;
            };
            stack.push((rest, below));
            if is_float(child) && floats > 0 {
                floats -= 1;
                *adjoining |= side_bit(child.style.float, cb.rtl);
                continue;
            }
            let s = &child.style;
            if clear_bits(clear_side(s.clear, cb.rtl)) & *adjoining != 0 {
                return (set, MarginEnd::Cleared);
            }
            if left == 0 {
                break;
            }
            left -= 1;
            set = set.join_quirky(
                resolve_margin(&s.margin.top, cbw).unwrap_or(0.0),
                s.quirky_margins.0,
            );
            let marked = matches!(child.extra.as_deref(), Some(BoxExtra::Marker(..)));
            let plain = (s.display == Display::ListItem
                || matches!(s.display, Display::Block | Display::RunIn))
                && matches!(
                    child.kind,
                    crate::BoxKind::Block | crate::BoxKind::AnonymousBlock
                )
                && matches!(child.extra.as_deref(), None | Some(BoxExtra::Marker(..)))
                && !s.writing_mode.is_vertical()
                && !establishes_bfc(s);
            if !plain || s.border_width.top > 0.0 || resolve_lp(&s.padding.top, cbw) > 0.0 {
                break;
            }
            let zero = |v: &LengthPercentageAuto| {
                matches!(v, LengthPercentageAuto::Auto) || *v == LengthPercentageAuto::Px(0.0)
            };
            // An empty list item is as tall as its marker.
            let open = !marked
                && s.border_width.bottom <= 0.0
                && resolve_lp(&s.padding.bottom, cbw) <= 0.0
                && zero(&s.height)
                && zero(&s.min_height)
                && s.aspect_ratio.is_none()
                && !s.size_keywords.any();
            let below = open.then(|| {
                let margin = resolve_margin(&s.margin.bottom, cbw).unwrap_or(0.0);
                (margin, s.quirky_margins.1)
            });
            match &child.content {
                BoxContent::Blocks(children) => stack.push((children, below)),
                BoxContent::Inline(_) if may_have_line(child) => break,
                BoxContent::Inline(_) => stack.push((&[], below)),
            }
        }
        (set, MarginEnd::Content)
    }

    /// How far `clear` on `child` moves it down from the hypothetical top border edge `edge`.
    /// `rtl` is the direction of the containing block.
    fn clearance_at(&self, child: &BoxNode, edge: f32, rtl: bool) -> f32 {
        match clear_side(child.style.clear, rtl) {
            Clear::None => 0.0,
            clear => self.floats.borrow().clearance(clear, edge),
        }
    }

    /// Where the in-flow box `i` of `boxes` goes in [`Self::flow_blocks_range`]: its clearance,
    /// its containing block (beside the floats when it avoids them) and the margins that adjoin
    /// it. `trim` is whether `text-box-trim` applies to its first and last line.
    #[inline(never)]
    fn place_child(
        &self,
        boxes: &[BoxNode],
        i: usize,
        child_cb: ContainingBlock,
        g: &Geometry,
        trim: (bool, bool),
        st: &mut Flowed<'_>,
    ) -> ChildPlace {
        let child = &boxes[i];
        // `clear` moves the box below the floats it clears (CSS 2.1 §9.5.2). Its hypothetical
        // top border edge is where it would be without `clear`: its top margin collapses with
        // the preceding margins in flow.
        let mt = resolve_margin(&child.style.margin.top, child_cb.width).unwrap_or(0.0);
        let hypothetical = finite(st.cursor + st.pending.join(mt).resolve());
        let mut clearance = self.clearance_at(child, hypothetical, child_cb.rtl);
        // A block that establishes a block formatting context does not overlap the floats
        // beside it (CSS 2.1 §9.5): it is narrowed to the space beside them or moved below.
        let mut cb = child_cb;
        let mut avoiding = avoids_floats(child) && !self.floats.borrow().is_empty();
        let clear0 = clearance;
        // A float before the first content of the parent would move down with the parent by the
        // top margin of this box: the box always clears it, and its margin stays out of the
        // parent's. Its clearance can then be negative.
        if st.content_y.is_some() {
            self.adjoining.set(0);
        }
        let adjoining = self.adjoining.get();
        let top = finite(st.cursor + st.pending.resolve());
        let below = match clear_bits(clear_side(child.style.clear, cb.rtl)) & adjoining {
            0 => 0.0,
            _ => self.clearance_at(child, top, cb.rtl),
        };
        let mut cleared = below > 0.0;
        if cleared {
            let mut edge = finite(top + below);
            if avoiding {
                let more;
                (cb, more) = self.avoid_floats_at(child, child_cb, edge, 0.0);
                edge = finite(edge + more);
                avoiding = false;
            }
            clearance = finite(edge - hypothetical);
        } else {
            if avoiding {
                (cb, clearance) = self.avoid_floats_at(child, child_cb, hypothetical, clearance);
            }
            cleared = clearance > 0.0;
        }
        if cleared && st.content_y.is_none() {
            // The clearance is inside this flow: the content starts above it (the parent's own
            // top margins resolve there), not at the moved child.
            st.content_y = Some(finite(st.cursor + st.pending.resolve()));
        }
        if st.content_y.is_none() && !is_float(child) && !cleared {
            let own = std::slice::from_ref(child);
            let mut sides = adjoining;
            match self.margins_after(own, 0, child_cb, &mut sides).1 {
                // An empty box above the first content moves down with its parent.
                MarginEnd::Open => {
                    let after = self.margins_after(boxes, i + 1, child_cb, &mut sides);
                    self.following.set(Some(st.margins_with(after)));
                }
                MarginEnd::Content => self.adjoining.set(0),
                MarginEnd::Cleared => {}
            }
        } else {
            self.adjoining.set(0);
        }
        cb.trim_start = trim.0 && may_have_line(child);
        cb.trim_end = trim.1;
        let flow = self.child_flow(child, cb);
        let mut y = finite(st.cursor + clearance);
        // Whether the box's start/end margin would collapse with its parent's if the parent's
        // sizing properties were initial (CSS Box Sizing 4 §4.2).
        let adjoin = Adjoin {
            top: i == 0 && !cleared && !g.bfc && g.pt == 0.0 && g.bt == 0.0,
            bottom: !g.bfc
                && g.pb == 0.0
                && g.bb == 0.0
                && !boxes[i + 1..].iter().any(|c| !is_float(c)),
        };
        // Clearance separates the preceding margins from this box (CSS 2.1 §8.3.1).
        // Keep its hypothetical border edge, but consume the preceding set here. Otherwise a
        // zero-height clearing block passes those margins on a second time to the following box.
        let incoming = if cleared && !avoiding {
            y = finite(hypothetical + clearance - mt);
            CollapsedMargin::default()
        } else {
            st.pending
        };
        ChildPlace {
            cb,
            clearance,
            cleared,
            clear0,
            hypothetical,
            avoiding,
            y,
            incoming,
            flow,
            adjoin,
        }
    }

    /// Takes the result `r` of the in-flow box `i` placed at `place` into `st` (see
    /// [`Self::flow_blocks_range`]): laid out again beside floats found below its top edge, a
    /// float after its text laid out ahead into `ready`. Whether the box has a first line.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn finish_child<'b>(
        &self,
        mut r: Box<BlockResult<'b>>,
        boxes: &'b [BoxNode],
        i: usize,
        child_cb: ContainingBlock,
        mut place: ChildPlace,
        ready: &mut Option<(usize, Box<BlockResult<'b>>)>,
        st: &mut Flowed<'b>,
    ) -> bool {
        let child = &boxes[i];
        if place.avoiding
            && self.float_relayouts.get() > 0
            && self.flex_relayout_work.get() > 0
            && let Some((cb2, clearance2)) = self.replace_beside_floats(
                &mut r,
                child,
                child_cb,
                (place.cb, place.clearance),
                (place.hypothetical, place.clear0),
                (st.cursor, st.pending, place.adjoin),
            )
        {
            (place.cb, place.clearance) = (cb2, clearance2);
            place.flow = self.child_flow(child, place.cb);
            place.y = finite(st.cursor + place.clearance);
        }
        let has_line = r.first_baseline.is_some();
        if child.kind == crate::BoxKind::AnonymousBlock
            && let Some(next) = boxes.get(i + 1)
            && is_float(next)
            && let Some(f) = self.float_beside_text(
                &mut r,
                (child, next),
                (place.cb, child_cb),
                place.y,
                st.pending,
                place.flow,
            )
        {
            *ready = Some((i + 1, f));
        }
        st.absorb(
            r,
            child_cb,
            (place.cleared || place.clearance > 0.0).then_some(place.y),
            child.inline_relative.as_deref(),
        );
        has_line
    }

    /// Places the float `child` of [`Self::flow_blocks_range`] at the flow position `y` (laid out now, or `early` when it
    /// was laid out ahead of its turn beside the preceding text). A separate function so that its
    /// `BlockResult` does not enlarge the frame of the recursive block flow: that frame is on the
    /// stack once per nesting level (up to [`crate::MAX_DEPTH`]).
    #[inline(never)]
    fn flow_float<'b>(
        &self,
        child: &'b BoxNode,
        child_cb: ContainingBlock,
        y: f32,
        early: Option<Box<BlockResult<'b>>>,
        st: &mut Flowed<'b>,
    ) {
        let r = match early {
            Some(r) => *r,
            None => self.layout_float(child, child_cb, y),
        };
        st.abs.extend(r.abs);
        // Floats paint in tree order with the in-flow content (see `lode-paint`).
        st.children.push(r.layout);
    }

    /// When `next`, the float after the anonymous block `child` whose layout is `r`, fits beside
    /// the last line of `child`'s text (see [`Self::flow_blocks`]), lays the float out, registered
    /// at the top of that line, lays `child` out again around it into `r` and returns the float
    /// for its turn. A separate function so that the frames of the recursive layout stay small.
    #[inline(never)]
    fn float_beside_text<'b>(
        &self,
        r: &mut BlockResult<'b>,
        (child, next): (&'b BoxNode, &'b BoxNode),
        (cb, parent_cb): (ContainingBlock, ContainingBlock),
        y: f32,
        pending: CollapsedMargin,
        flow: Flow,
    ) -> Option<Box<BlockResult<'b>>> {
        if !matches!(child.content, BoxContent::Inline(_))
            || next.style.clear != Clear::None
            || self.floats.borrow().len() >= MAX_FLOATS
            || self.float_relayouts.get() == 0
            || self.flex_relayout_work.get() == 0
        {
            return None;
        }
        let line_y = self.line_beside_float(r, next, parent_cb)?;
        // The float fits beside the last line of the text: place it there, and lay the text out
        // again around it.
        self.float_relayouts.set(self.float_relayouts.get() - 1);
        let before = self.block_layouts.get();
        let fr = self.layout_float(next, parent_cb, line_y);
        *r = *self.layout_block(child, cb, y, pending, flow);
        self.charge_relayout(before);
        Some(Box::new(fr))
    }

    /// Where the float `next` goes when it fits beside the last line of the text laid out in `r`:
    /// the top of that line. `None` when it does not fit on the line next to the text already
    /// there (or the text has no lines).
    #[inline(never)]
    fn line_beside_float(
        &self,
        r: &BlockResult<'_>,
        next: &BoxNode,
        cb: ContainingBlock,
    ) -> Option<f32> {
        let line = r.layout.lines.last()?;
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for f in &line.fragments {
            lo = lo.min(f.origin.x);
            hi = hi.max(f.origin.x + f.width);
        }
        for a in &line.atomics {
            let m = a.layout.dimensions.margin_box();
            lo = lo.min(m.x);
            hi = hi.max(m.x + m.width);
        }
        let used = if hi > lo { finite(hi - lo) } else { 0.0 };
        let style = &next.style;
        let (ml, mr) = (
            resolve_margin(&style.margin.left, cb.width).unwrap_or(0.0),
            resolve_margin(&style.margin.right, cb.width).unwrap_or(0.0),
        );
        let margins = ml + mr;
        let w = float_width(self, next, cb.width, cb.height)
            + horizontal_edges(style, cb.width)
            + margins;
        (used + non_negative(w) <= line.rect.width + FIT_EPSILON).then_some(line.rect.y)
    }

    /// The containing block for the in-flow block `child` that establishes a block formatting
    /// context and whose hypothetical top border edge is at `edge` (CSS 2.1 §9.5): the space
    /// beside the floats that intersect that edge, with the amount to move down when the box
    /// does not fit there (below the floats, at the next float bottom that leaves room, or past
    /// all of them). Only the floats at the top edge are avoided (the height is not known before
    /// the box is laid out), and a percentage `margin` resolves against the narrowed width.
    /// Widths from an intrinsic keyword count as `auto`; an `auto` width fills the space beside
    /// the floats, and does not go beside a float that leaves it no room (for a table, one that
    /// leaves it less than its minimum content width).
    #[inline(never)]
    fn avoid_floats(
        &self,
        child: &BoxNode,
        cb: ContainingBlock,
        edge: f32,
        extent: f32,
    ) -> (ContainingBlock, f32) {
        let style = &child.style;
        let floats = self.floats.borrow();
        let edges = horizontal_edges(style, cb.width);
        let (ml, mr) = (
            resolve_margin(&style.margin.left, cb.width).unwrap_or(0.0),
            resolve_margin(&style.margin.right, cb.width).unwrap_or(0.0),
        );
        let margins = ml + mr;
        let sizes = width_sizes(style, Some(cb.width), edges, None, None, margins);
        let limits = (sizes.min.unwrap_or(0.0), sizes.max.unwrap_or(MAX_COORD));
        let own = || {
            self.fits_content(child, cb)
                .then(|| self.content_intrinsic(child).max)
        };
        let mut fixed = (sizes.width.or_else(own)).map(|w| clamp_size(w, limits));
        let mut min = limits.0;
        if let Some(r) = child.replaced() {
            // A replaced box has its used width from the replaced sizing rules (§10.3.4).
            let w =
                crate::replaced::used_size(style, r.natural(style), Some(cb.width), cb.height).0;
            fixed = Some(w);
        }
        if style.display == Display::Table {
            // A table is never narrower than its minimum content width (CSS 2.1 §17.5.2): when
            // that does not fit beside the floats it goes below them.
            let table_min = self.table_intrinsic(child).min;
            fixed = fixed.map(|w| w.max(table_min));
            min = min.max(table_min);
        }
        let need = finite(fixed.unwrap_or(min) + edges + margins);
        let (cb_left, cb_right) = (cb.x, finite(cb.x + cb.width));
        let mut y = edge;
        for _ in 0..=floats.len() {
            let Some(bottom) = floats.next_bottom(y, extent) else {
                // No float at this edge: the normal containing block.
                return (cb, finite(y - edge));
            };
            let (l, r) = floats.range(y, extent, cb_left, cb_right);
            let room = r - l;
            // Only the border box avoids the floats: a margin may reach under a float.
            let (tl, tr) = (
                ml.clamp(0.0, (l - cb_left).max(0.0)),
                mr.clamp(0.0, (cb_right - r).max(0.0)),
            );
            if need - tl - tr <= room + FIT_EPSILON && (fixed.is_some() || room > FIT_EPSILON) {
                let narrowed = ContainingBlock {
                    x: l - tl,
                    width: room + tl + tr,
                    height: cb.height,
                    rtl: cb.rtl,
                    justify_items: cb.justify_items,
                    trim_start: cb.trim_start,
                    trim_end: cb.trim_end,
                };
                return (narrowed, finite(y - edge));
            }
            y = bottom;
        }
        (cb, finite(y - edge))
    }

    /// The containing block and clearance of the in-flow block `child` that avoids floats, with
    /// its top border edge at `hypothetical + clearance`: narrowed beside the floats at that
    /// edge or moved below them (see [`Self::avoid_floats`]). Out of line to keep the frame of
    /// the recursive block flow small.
    #[inline(never)]
    fn avoid_floats_at(
        &self,
        child: &BoxNode,
        child_cb: ContainingBlock,
        hypothetical: f32,
        clearance: f32,
    ) -> (ContainingBlock, f32) {
        let edge = finite(hypothetical + clearance);
        let (narrowed, down) = self.avoid_floats(child, child_cb, edge, FIT_EPSILON);
        (narrowed, finite(clearance + down))
    }

    /// With the height of `child` known from its layout `r` (placed in `(cb, clearance)`), the
    /// floats that start below its top edge but beside its border box count too: when they leave
    /// less room than assumed, lays it out again in the new containing block and returns that
    /// and the clearance (replacing `r`); `clear0` is the clearance before it avoided floats. Uses the relayout budget.
    #[inline(never)]
    fn replace_beside_floats<'b>(
        &self,
        r: &mut BlockResult<'b>,
        child: &'b BoxNode,
        child_cb: ContainingBlock,
        (cb, clearance): (ContainingBlock, f32),
        (hypothetical, clear0): (f32, f32),
        (cursor, pending, adjoin): (f32, CollapsedMargin, Adjoin),
    ) -> Option<(ContainingBlock, f32)> {
        let h = r.layout.dimensions.border_box().height;
        if h <= FIT_EPSILON {
            return None;
        }
        let edge = finite(hypothetical + clear0);
        let (mut cb2, down2) = self.avoid_floats(child, child_cb, edge, h);
        cb2.trim_start = cb.trim_start;
        cb2.trim_end = cb.trim_end;
        let clearance2 = finite(clear0 + down2);
        if (cb2.x, cb2.width, clearance2) == (cb.x, cb.width, clearance) {
            return None;
        }
        self.float_relayouts.set(self.float_relayouts.get() - 1);
        let flow = self.child_flow(child, cb2);
        let y = finite(cursor + clearance2);
        let before = self.block_layouts.get();
        *r = *self.layout_block_adjoining(child, cb2, y, pending, flow, adjoin);
        self.charge_relayout(before);
        Some((cb2, clearance2))
    }

    /// Lays out and places the floating block `child` at the flow position `y`, against the
    /// left or right edge of `cb` and below the floats of the block formatting context it does
    /// not fit beside (CSS 2.1 §10.3.5, §10.6.5, §9.5.1). Its margins do not collapse and it
    /// takes no space in the flow: the caller keeps the flow cursor and the parent's height
    /// untouched.
    #[inline(never)]
    fn layout_float<'b>(&self, child: &'b BoxNode, cb: ContainingBlock, y: f32) -> BlockResult<'b> {
        let (mut r, f) = self.measure_float(child, cb, y);
        let at = self.floats.borrow_mut().place(
            f.side,
            (f.width, f.height),
            y,
            (cb.x, cb.width),
            f.shape,
        );
        settle_float(&mut r, child, cb, at);
        *r
    }

    /// The layout of the float `child` before it is placed.
    #[inline(never)]
    fn measure_float<'b>(
        &self,
        child: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
    ) -> (Box<BlockResult<'b>>, LineFloat) {
        let width = match self.child_flow(child, cb) {
            Flow::Table { width } => width,
            _ => float_width(self, child, cb.width, cb.height),
        };
        let r = self.layout_block(
            child,
            cb,
            y,
            CollapsedMargin::default(),
            Flow::Float { width },
        );
        let m = r.layout.dimensions.margin_box();
        let style = self.style_of(child);
        // The float area (CSS Shapes 1 §3): the shape resolved against its reference box and
        // grown by `shape-margin`, moved to be relative to the margin box's top-left corner
        // (where `place` records it).
        let shape = style.shape_outside.as_deref().map(|outside| {
            let margin = crate::shape::resolve_margin(&style.shape_margin, cb.width);
            let mut s = crate::shape::resolve(
                outside,
                margin,
                style.shape_image_threshold,
                &r.layout.dimensions,
                self.images,
            )
            .unwrap_or_else(crate::shape::FloatShape::empty);
            s.shift(-m.x, -m.y);
            s
        });
        let f = LineFloat {
            abs: 0,
            side: float_side(child.style.float, cb.rtl),
            clear: clear_side(child.style.clear, cb.rtl),
            width: m.width,
            height: m.height,
            shape,
        };
        (r, f)
    }

    /// Lays out the floats among the inline content of `b`; the lines place them. In a box, for the
    /// frame of [`Self::flow_inline`], which is on the stack at every level.
    #[inline(never)]
    fn measure_line_floats<'b>(
        &self,
        b: &'b BoxNode,
        g: &Geometry,
        y: f32,
    ) -> Option<Box<LineFloats<'b>>> {
        if !b.abs.iter().any(|a| is_float(&a.node)) {
            return None;
        }
        let mut out: Box<LineFloats<'b>> = Box::default();
        let cb = self.line_float_cb(b, g);
        for (i, a) in b.abs.iter().enumerate() {
            if is_float(&a.node) {
                let (r, f) = self.measure_float(&a.node, cb, y);
                out.results.push(*r);
                out.floats.push(LineFloat { abs: i, ..f });
            }
        }
        Some(out)
    }

    /// The containing block of the floats in the lines of `b`.
    fn line_float_cb(&self, b: &BoxNode, g: &Geometry) -> ContainingBlock {
        ContainingBlock {
            x: g.h.content_x,
            width: g.h.width,
            height: self.percent_base(b, g),
            rtl: self.style_of(b).direction == lode_css::Direction::Rtl,
            justify_items: AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        }
    }

    /// Takes the floats where the lines of `b` `placed` them.
    #[inline(never)]
    fn take_line_floats<'b>(
        &self,
        b: &'b BoxNode,
        g: &Geometry,
        st: &mut Flowed<'b>,
        floats: LineFloats<'b>,
        placed: Vec<Option<FloatRect>>,
    ) {
        let cb = self.line_float_cb(b, g);
        for ((mut r, f), at) in floats.results.into_iter().zip(floats.floats).zip(placed) {
            let Some(at) = at else { continue };
            settle_float(&mut r, &b.abs[f.abs].node, cb, (at.x, at.top));
            self.floats.borrow_mut().add(at);
            st.abs.extend(r.abs);
            st.children.push(r.layout);
        }
    }

    /// The lines of `b`.
    #[inline(never)]
    fn flow_inline<'b>(
        &self,
        b: &'b BoxNode,
        items: &'b [crate::box_gen::InlineItem],
        g: &Geometry,
        y: f32,
        top_set: CollapsedMargin,
        st: &mut Flowed<'b>,
    ) {
        let start = st
            .content_y
            .unwrap_or_else(|| finite(y + top_set.resolve()));
        // `text-overflow` with an ellipsis or string needs a clipping block; the anonymous
        // blocks of a clipping block carry its value (see `box_gen`).
        let __s = self.style_of(b);
        let style = &*__s;
        let ellipsis = !style.text_overflow.is_clip()
            && (style.overflow_x != lode_css::Overflow::Visible
                || b.kind == crate::BoxKind::AnonymousBlock);
        let floats = self.measure_line_floats(b, g, start);
        let flow = layout_inline(
            (items, floats.as_deref().map_or(&[], |f| &f.floats)),
            style,
            b.first_line.as_deref(),
            ellipsis,
            self,
            (g.h.content_x, start, g.h.width),
            self.percent_base(b, g),
        );
        self.take_lines(b, g, st, start, *flow, floats);
    }

    /// The part of [`Self::flow_inline`] after the recursion.
    #[inline(never)]
    fn take_lines<'b>(
        &self,
        b: &'b BoxNode,
        g: &Geometry,
        st: &mut Flowed<'b>,
        start: f32,
        flow: crate::inline::InlineFlow<'b>,
        line_floats: Option<Box<LineFloats<'b>>>,
    ) {
        let crate::inline::InlineFlow {
            mut lines,
            mut statics,
            mut escaped,
            floats: placed,
            initials,
        } = flow;
        if let Some(floats) = line_floats {
            self.take_line_floats(b, g, st, *floats, placed);
        }
        // The exclusion area of a drop cap continues into the following blocks of this block
        // formatting context (CSS Inline Layout 3 §7.9.2).
        if !initials.is_empty() {
            let mut floats = self.floats.borrow_mut();
            for e in initials {
                floats.add_initial(e);
            }
        }
        let __s = self.style_of(b);
        let style = &*__s;
        trim_inline_lines(
            self.text,
            style,
            &mut lines,
            &mut statics,
            &mut escaped,
            g.trim_start,
            g.trim_end,
        );
        st.lines = lines;
        let text_work: usize = st
            .lines
            .iter()
            .flat_map(|l| &l.fragments)
            .map(|f| 1 + f.glyphs.len() / 4)
            .sum();
        self.block_layouts
            .set(self.block_layouts.get().saturating_add(text_work));
        if self.grid_measure_depth.get() >= 2 {
            self.grid_measure_work
                .set(self.grid_measure_work.get().saturating_sub(text_work));
        }
        st.first_baseline = st.lines.first().map(|l| l.baseline);
        if let Some(last) = st.lines.last() {
            st.baseline = Some(last.baseline);
            st.last_baseline = Some(last.baseline);
            st.content_y = Some(start);
            st.cursor = finite(last.rect.y + last.rect.height + statics.cleared);
            st.pending = CollapsedMargin::default();
            st.has_content = true;
        }
        self.place_inline_abs(b, g, st, start, statics, escaped);
    }

    /// Records the out-of-flow boxes of the inline content of `b` (see [`crate::inline`]): a box
    /// is where its marker was in the lines (CSS 2.1 §10.6.4: where it would have been, as an
    /// inline-level box on the line, or below the line when it was block-level), against the
    /// padding boxes of the `position: relative` inline element around it when there is one, else
    /// the containing block of `b`'s own. A box without a marker (nothing in the lines held it)
    /// is where the content starts.
    #[inline(never)]
    fn place_inline_abs<'b>(
        &self,
        b: &'b BoxNode,
        g: &Geometry,
        st: &mut Flowed<'b>,
        start: f32,
        statics: crate::inline::InlineStatics,
        escaped: Vec<crate::inline::Escaped<'b>>,
    ) {
        // By box (the markers are recorded in line order; there is one per box).
        let mut recs: Vec<Option<&crate::inline::StaticPos>> = vec![None; b.abs.len()];
        for p in &statics.positions {
            if let Some(slot) = recs.get_mut(p.abs) {
                *slot = Some(p);
            }
        }
        let containing: std::collections::HashMap<_, _> =
            statics.containing.iter().copied().collect();
        let mut waiting = Vec::with_capacity(b.abs.len() + escaped.len());
        for (index, a) in b.abs.iter().enumerate() {
            if is_float(&a.node) {
                continue;
            }
            let Some(rec) = recs[index] else {
                if st.content_y.is_none() {
                    st.early_abs.push(st.abs.len());
                }
                st.abs.push(PendingAbs::new(&a.node, g.h.content_x, start));
                continue;
            };
            let (x, y) = if a.node.style.inline_origin {
                (rec.x, rec.y)
            } else {
                // A block-level box is below the line it follows, unless that is empty.
                let below = if rec.content_before { rec.height } else { 0.0 };
                (g.h.content_x, finite(rec.y + below))
            };
            waiting.push((PendingAbs::new(&a.node, x, y), rec.containing));
        }
        waiting.extend(escaped.into_iter().map(|e| (e.abs, e.containing)));
        for (pending, owner) in waiting {
            let cb = owner.and_then(|n| containing.get(&n).copied());
            match cb {
                Some(rect) => {
                    let rest = self.claim(
                        vec![pending],
                        rect,
                        owner,
                        ClaimTarget::Children(&mut st.children),
                        false,
                    );
                    st.abs.extend(rest);
                }
                None => {
                    if st.content_y.is_none() {
                        st.early_abs.push(st.abs.len());
                    }
                    st.abs.push(pending);
                }
            }
        }
    }

    /// Resolves the height and margins of `b` once its content is laid out in `st` and builds the
    /// result. `floats_bottom` is the bottom margin edge of the lowest float of the block
    /// formatting context that `b` establishes, if it establishes one and has floats.
    #[inline(never)]
    fn close_block<'b>(
        &self,
        b: &'b BoxNode,
        g: &Geometry,
        y: f32,
        mut st: Flowed<'b>,
        floats_bottom: Option<f32>,
    ) -> BlockResult<'b> {
        // `line-clamp`: the content ends after line N, or after the last line that fits the
        // definite height or `max-height` (`line-clamp: auto`).
        let clamp_style = self.style_of(b);
        let cut = if clamp_style.effective_line_clamp_auto() {
            // The limit of the content box: `height` / `max-height` (already content-box sizes),
            // the maximum first and then `min-height` (which wins when they conflict).
            let limit = match (g.specified_height, g.max_h) {
                (Some(h), Some(m)) => Some(h.min(m)),
                (h, m) => h.or(m),
            }
            .map(|l| l.max(g.min_h));
            match (limit, st.content_y) {
                (Some(limit), Some(content_y)) => crate::line_clamp::clamp_auto(
                    self.text,
                    (&clamp_style, b.node),
                    &mut st.children,
                    &mut st.lines,
                    content_y,
                    limit,
                ),
                _ => None,
            }
        } else {
            None
        };
        // Apply the count after the block-size limit. The earlier cut wins.
        let cut = clamp_style
            .effective_line_clamp()
            .and_then(|n| {
                crate::line_clamp::clamp(
                    self.text,
                    (&clamp_style, b.node),
                    &mut st.children,
                    &mut st.lines,
                    n,
                )
            })
            .or(cut);
        let floats_bottom = if let Some(cut) = cut {
            // The pre-clamp float list can include boxes on discarded lines.
            // Only surviving floats can make the formatting context taller.
            st.cursor = cut.bottom;
            st.baseline = cut.baseline;
            if cut.baseline.is_none() {
                // No line is shown: there is no first baseline either.
                st.first_baseline = None;
            }
            st.last_baseline = cut.baseline;
            st.pending = CollapsedMargin::default();
            floats_bottom.and_then(|_| crate::line_clamp::float_bottom(&st.children))
        } else {
            floats_bottom
        };
        if st.first_baseline.is_none() && matches!(b.extra.as_deref(), Some(BoxExtra::Marker(..))) {
            self.marker_line(b, y, &mut st);
        }
        let zero_height = g.specified_height.is_none_or(|h| h == 0.0) && g.min_h == 0.0 && !g.fills;
        if !st.has_content && !g.separated_top && !g.separated_bottom && zero_height {
            // Collapses through: top and bottom margins (and those of the empty
            // children) all adjoin.
            let border_y = match st.following {
                Some(set) => {
                    let top = finite(y + st.pending.join_set(set).resolve());
                    for &i in &st.early_abs {
                        if let Some(a) = st.abs.get_mut(i) {
                            a.y = top;
                        }
                    }
                    top
                }
                None => finite(y + st.pending.resolve()),
            };
            let dims = dimensions(g, border_y, 0.0);
            let quirky = self.style_of(b).quirky_margins.1;
            let margin_out = st.pending.join_quirky(g.mb, quirky);
            return self.finish(b, dims, st, (margin_out, true));
        }

        let content_y = match st.content_y {
            Some(cy) => cy,
            None => {
                // Not collapsing through but nothing resolved the top margins yet:
                // they (including empty children's) resolve above this box.
                let cy = finite(y + st.pending.resolve());
                st.cursor = cy;
                st.pending = CollapsedMargin::default();
                cy
            }
        };
        // An out-of-flow box before the first in-flow content sits where that content starts
        // (CSS 2.1 §10.6.4: where the box would be in flow), after the margins that collapse
        // through this box and any that followed it were resolved.
        for &i in &st.early_abs {
            if let Some(a) = st.abs.get_mut(i) {
                a.y = content_y;
            }
        }
        let (cursor, pending) = (st.cursor, st.pending);
        // Size containment (`container-type: size`, `contain: size`): an `auto` height
        // ignores the contents, which overflow.
        let contained = size_containment(&self.style_of(b)).1;
        let below = CollapsedMargin::default().join_quirky(g.mb, self.style_of(b).quirky_margins.1);
        let quirky = self.quirky_box(b);
        let inner_end = match quirky {
            Some(QuirkyBox::Cell | QuirkyBox::Body) => pending.at_quirky_end(),
            _ => pending.resolve(),
        };
        let filled;
        let g = if g.fills {
            let mut end = below;
            if !g.separated_bottom {
                end = pending.join_set(below);
                end.quirky_start = false;
            }
            filled = fill_body(g, finite(content_y - y + end.resolve()));
            &filled
        } else {
            g
        };
        let (height, margin_out) = match g.specified_height {
            None if contained => (g.clamp_h(0.0), below),
            Some(hgt) => (
                ratio_grown_height(g, hgt, cursor + inner_end - content_y),
                below,
            ),
            None if !g.separated_bottom
                && !st.pending_cleared
                && g.clamp_h(cursor - content_y) == cursor - content_y =>
            {
                // The last child's bottom margin collapses with ours.
                (cursor - content_y, pending.join_set(below))
            }
            None => (g.clamp_h(finite(cursor + inner_end - content_y)), below),
        };
        // A block formatting context is as tall as its floats (CSS 2.1 §10.6.7): an auto
        // content height grows to the bottom margin edge of the lowest one. A definite height
        // and size containment ignore the floats (they overflow the box), and `min-height` /
        // `max-height` clamp the grown height (CSS 2.1 §10.7).
        let height = match floats_bottom {
            Some(bottom) if g.specified_height.is_none() && !contained => {
                g.clamp_h(finite(height.max(finite(bottom - content_y))))
            }
            _ => height,
        };
        // The block-axis intrinsic keywords use the content's block size: the height the box
        // would have with `height: auto` (a block formatting context as tall as its floats,
        // size containment ignoring the content), before `min-height` / `max-height` apply
        // (CSS Box Sizing 3 §3.2).
        let height = if g.has_intrinsic_height() {
            let content_h = if contained {
                0.0
            } else {
                let mut h = if g.separated_bottom {
                    finite(cursor + pending.resolve() - content_y)
                } else {
                    // The last child's bottom margin collapses out of the box.
                    finite(cursor - content_y)
                };
                if let Some(bottom) = floats_bottom
                    && g.specified_height.is_none()
                {
                    h = finite(h.max(finite(bottom - content_y)));
                }
                non_negative(h)
            };
            g.keyword_height(height, content_h)
        } else {
            height
        };
        let content_h = {
            let flow = finite(cursor + pending.resolve() - content_y);
            floats_bottom.map_or(flow, |bottom| flow.max(finite(bottom - content_y)))
        };
        let free = finite(non_negative(height) - content_h);
        let align = self.content_align(b, g);
        if free != 0.0 && align != ContentAlign::START && (free > 0.0 || !align.safe) {
            shift_content(&mut st, finite(free * align.fraction));
        }
        let border_y = finite(content_y - g.bt - g.pt);
        let dims = dimensions(g, border_y, non_negative(height));
        self.finish(b, dims, st, (margin_out, false))
    }

    /// The content size that the `size` of a text field, or the `cols` and `rows` of a `textarea`,
    /// gives it instead of its text (HTML §15.5.4 and §15.5.18); a field has no height of its own.
    /// The presentational hints carry the characters and lines as the px of
    /// `contain-intrinsic-size`.
    #[inline(never)]
    pub(crate) fn text_control_size(&self, b: &BoxNode) -> Option<(f32, Option<f32>)> {
        let e = self.html_element(b)?;
        let style = self.style_of(b);
        let rows = match e.name.as_str() {
            "textarea" => Some(2.0),
            "input" => match lode_dom::forms::input_type(e)? {
                _ if lode_dom::date_fields::Kind::of(e).is_some() => {
                    return self.date_field_size(b.node?, &style);
                }
                t if t.is_text_field() => None,
                lode_dom::forms::InputType::File => {
                    // Room for 34 digits (Chromium).
                    let font = crate::inline::vertical_metrics(self.text, &style);
                    let digit = self.label_width("0", &font, &style);
                    return Some((finite((34.0 * digit).ceil()), None));
                }
                lode_dom::forms::InputType::Checkbox | lode_dom::forms::InputType::Radio
                    if style.appearance.draws_native() =>
                {
                    let size = finite(non_negative(13.0 * style.effective_zoom));
                    return Some((size, Some(size)));
                }
                _ => return None,
            },
            _ => return None,
        };
        if style.field_sizing == lode_css::FieldSizing::Content {
            return None;
        }
        let font = crate::inline::vertical_metrics(self.text, &style);
        let (average, widest) = self.text.field_chars(font.font, font.size);
        // Without the hint (`all: unset`) it has the default size.
        let hint =
            |v: Option<f32>, default| v.map_or(default, |v| non_negative(v / style.effective_zoom));
        let columns = hint(style.contain_intrinsic_width.length, 20.0);
        let height = rows.map(|rows| {
            let rows = hint(style.contain_intrinsic_height.length, rows);
            finite(rows * font.line_height)
        });
        /// The width of the scroll bar Chromium keeps room for.
        const SCROLLBAR: f32 = 15.0;
        // Chromium's sums: a field has room for its widest character once, a `textarea` for its
        // scroll bar.
        let width = if rows.is_none() {
            (average * (columns - 1.0) + widest).ceil()
        } else {
            (average * columns).ceil() + SCROLLBAR
        };
        Some((finite(width), height))
    }

    /// The content size of the date or time input `node`: its fields at their longest, and its
    /// sign (Chromium's sums).
    fn date_field_size(&self, node: NodeId, style: &ComputedStyle) -> Option<(f32, Option<f32>)> {
        use lode_dom::date_fields::{Kind, date_fields};
        let fields = date_fields(self.doc, node)?;
        let font = crate::inline::vertical_metrics(self.text, style);
        let zoom = style.effective_zoom;
        let pad = 2.0 * crate::box_gen::DATE_FIELD_PADDING * zoom;
        let sum = |pieces: Vec<lode_dom::date_fields::Piece>| {
            pieces.iter().fold(0.0, |sum, p| {
                let text = self.label_width(&p.text, &font, style);
                sum + text + if p.field.is_some() { pad } else { 0.0 }
            })
        };
        let text = sum(fields.widest()).max(sum(fields.pieces())).ceil();
        let (width, height) = if fields.kind == Kind::Time {
            (28.0 * zoom, 20.0 * zoom)
        } else {
            (20.0 * zoom + font.size, 4.0 * zoom + font.size)
        };
        let height = height.max(font.line_height + pad);
        Some((finite(text + width), Some(finite(height))))
    }

    /// The width of `label` on one line in the control style `style`, whose font is `font`.
    fn label_width(
        &self,
        label: &str,
        font: &crate::inline::ItemFont,
        style: &ComputedStyle,
    ) -> f32 {
        crate::inline::tabbed_width(
            self.text,
            self.cache,
            (font.font, font.size),
            (style.letter_spacing, style.word_spacing),
            style.tab_size,
            label,
            0.0,
            &style.font_features(),
            crate::text_system::emoji_variant(style),
        )
    }

    /// The content width of a drop-down: that of its widest option, those of a group being
    /// indented, and the room around the label. At most [`MAX_OPTIONS`] options are measured.
    #[inline(never)]
    pub(crate) fn menu_width(&self, b: &BoxNode) -> Option<f32> {
        let e = self.html_element(b)?;
        let style = self.style_of(b);
        if e.name != "select"
            || lode_dom::forms::select_is_list_box(e)
            || style.field_sizing == lode_css::FieldSizing::Content
        {
            return None;
        }
        let select = b.node?;
        let font = crate::inline::vertical_metrics(self.text, &style);
        let mut widest = 0.0f32;
        let transforms = style.text_transform != lode_css::TextTransform::None
            || style.text_transform_extra != lode_css::TextTransformExtra::default();
        for mut label in menu_items(self.doc, select) {
            if transforms {
                let indent = label.len() - label.trim_start().len();
                let item = crate::box_gen::InlineItem::Text {
                    node: select,
                    style: style.clone(),
                    generated: Some(label[indent..].into()),
                    first_line: None,
                    option_selected: false,
                    marker: false,
                };
                label.truncate(indent);
                for p in crate::whitespace::process(&[item], self.doc) {
                    label.push_str(&p.text);
                }
            }
            widest = widest.max(self.label_width(&label, &font, &style));
        }
        let p = crate::box_gen::MENU_PADDING;
        let room = if style.appearance.draws_native() {
            (p.left + p.right) * style.effective_zoom
        } else {
            0.0
        };
        Some(finite(widest.ceil() + room))
    }

    /// The baseline of a form control as an atomic inline where it is not that of its content
    /// or its bottom margin edge: a field has that of its text although it clips, a checkbox,
    /// radio button or slider its bottom border edge, and a button without text the bottom of
    /// its content.
    #[inline(never)]
    pub(crate) fn control_baseline(&self, b: &BoxNode, r: &BlockResult<'_>) -> Option<f32> {
        use lode_dom::forms::InputType as T;
        let e = self.html_element(b)?;
        let d = &r.layout.dimensions;
        let content = finite(d.content.y + d.content.height);
        match e.name.as_str() {
            "button" => r.baseline.or(Some(content)),
            "input" => match lode_dom::forms::input_type(e)? {
                T::Checkbox | T::Radio if !self.style_of(b).appearance.draws_native() => r.baseline,
                T::Checkbox | T::Radio | T::Range => {
                    let b = d.border_box();
                    Some(finite(b.y + b.height))
                }
                T::Color => Some(content),
                _ => r.baseline,
            },
            _ => None,
        }
    }

    /// The HTML element whose own box `b` is.
    pub(crate) fn html_element(&self, b: &BoxNode) -> Option<&lode_dom::ElementData> {
        let e = self.doc.element(b.node?)?;
        (e.namespace == lode_dom::Namespace::Html && b.kind != crate::BoxKind::AnonymousBlock)
            .then_some(e)
    }

    /// Whether an `auto` width of the block-level box `b` is its `fit-content` width: that of a
    /// form control is, unlike that of other blocks (HTML §15.5.1), and that of a box which
    /// `justify-self` places.
    pub(crate) fn fits_content(&self, b: &BoxNode, cb: ContainingBlock) -> bool {
        let style = self.style_of(b);
        matches!(style.width, LengthPercentageAuto::Auto)
            && style.size_keywords.width == SizeKeyword::None
            && (self.is_form_control(b) || in_flow_align(&style, cb).is_some())
    }

    /// Whether `b` scrolls, so that it has no automatic minimum size (CSS Flexbox 1 §4.5, CSS
    /// Grid 1 §6.6). An `<input>` scrolls its text, but does not count as a scroll container.
    pub(crate) fn scrolls_content(&self, b: &BoxNode) -> bool {
        let style = self.style_of(b);
        (style.overflow_x.is_scrollable() || style.overflow_y.is_scrollable())
            && self.html_element(b).is_none_or(|e| e.name != "input")
    }

    pub(crate) fn is_form_control(&self, b: &BoxNode) -> bool {
        self.html_element(b)
            .is_some_and(|e| matches!(e.name.as_str(), "button" | "input" | "select" | "textarea"))
    }

    /// Where the content of the block container `b` goes in its content box when that is taller:
    /// `align-content` (CSS Box Alignment 3 §5.1.1), and the middle for a button, a drop-down
    /// and the one line of a text field (HTML §15.5). Tables align their cells themselves.
    fn content_align(&self, b: &BoxNode, g: &Geometry) -> ContentAlign {
        use lode_css::AlignContent as A;
        if g.is_flex || g.is_grid || g.is_table || b.replaced().is_some() {
            return ContentAlign::START;
        }
        let style = self.style_of(b);
        if style.display == Display::TableCell {
            return ContentAlign::START;
        }
        let safe = |fraction| ContentAlign {
            fraction,
            safe: true,
        };
        match style.align_content {
            A::Start | A::FlexStart | A::SpaceBetween | A::Baseline => return ContentAlign::START,
            A::Center | A::SafeCenter | A::SpaceAround | A::SpaceEvenly => return safe(0.5),
            A::End | A::FlexEnd | A::SafeEnd | A::SafeFlexEnd => return safe(1.0),
            A::Stretch => {}
        }
        let Some(e) = self.html_element(b) else {
            return ContentAlign::START;
        };
        match e.name.as_str() {
            "button" => safe(0.5),
            "input" => match lode_dom::forms::input_type(e) {
                Some(t) if t.is_push_button() => safe(0.5),
                Some(t) if t.is_text_field() => ContentAlign {
                    fraction: 0.5,
                    safe: false,
                },
                _ => ContentAlign::START,
            },
            "select" if !lode_dom::forms::select_is_list_box(e) => safe(0.5),
            _ => ContentAlign::START,
        }
    }

    /// Build the box and marker, retaining pending out-of-flow boxes for the
    /// caller. Kept out of line so box construction does not enlarge the frames of
    /// the recursive block layout.
    #[inline(never)]
    fn finish<'b>(
        &self,
        b: &'b BoxNode,
        dims: Dimensions,
        st: Flowed<'b>,
        (margin_out, collapsed_through): (CollapsedMargin, bool),
    ) -> BlockResult<'b> {
        let marker = self.marker(b, &dims, st.first_baseline);
        let abs = st.abs;
        BlockResult {
            layout: LayoutBox {
                kind: b.kind,
                node: b.node,
                order: b.order,
                style: self.style_of(b),
                dimensions: dims,
                children: st.children.into(),
                lines: st.lines.into(),
                marker,
                replaced: b.paint_content(),
                tracks: st.tracks,
            },
            baseline: st.baseline,
            margin_out,
            collapsed_through,
            first_baseline: st.first_baseline,
            last_baseline: st.last_baseline,
            abs,
        }
    }

    /// Lays out the pending out-of-flow boxes whose containing block is `cb` (a padding box) and
    /// appends them to `target`. `owner` is the element generating that containing block (`None`
    /// for the initial containing block). `fixed` boxes are laid out only when `take_fixed`
    /// (against the initial containing block); otherwise they, and the `fixed` descendants of
    /// the boxes laid out here, are returned for the caller to pass up. Boxes are laid out in
    /// flat tree order (by their tree-order key), so an absolutely positioned box sees the
    /// anchors that occur before it; the box lists are bounded by [`MAX_ABS_BOXES`].
    pub fn claim<'b>(
        &self,
        pending: Vec<PendingAbs<'b>>,
        cb: Rect,
        owner: Option<NodeId>,
        mut target: ClaimTarget<'_>,
        take_fixed: bool,
    ) -> Vec<PendingAbs<'b>> {
        // The queue is boxed and the steps around the recursive layout are out of line: this
        // frame is on the stack once per level of out-of-flow nesting.
        let mut queue = Box::new(ClaimQueue::new(pending));
        while let Some(p) = queue.next(take_fixed) {
            let area = self.claim_area(&p, cb, owner, &target, &mut queue.index);
            let anchors = match &target {
                ClaimTarget::Box(_) => queue.index.as_ref(),
                ClaimTarget::Children(_) => None,
            };
            if let Some(result) = self.resolve_abs(p, area, owner, anchors) {
                Self::claim_take(result, &mut target, &mut queue, &self.anchor_work);
            }
        }
        queue.rest
    }

    /// The containing block of the pending box `p` of [`Self::claim`] (`cb`, or the grid area
    /// its placement names), with the anchor index built in `index` when the box is the first
    /// to need it.
    #[inline(never)]
    fn claim_area(
        &self,
        p: &PendingAbs<'_>,
        cb: Rect,
        owner: Option<NodeId>,
        target: &ClaimTarget<'_>,
        index: &mut Option<AnchorIndex>,
    ) -> Rect {
        let [l, r, t, b] = p.area;
        let area = if p.area == [None; 4] {
            cb
        } else {
            let (left, top) = (l.unwrap_or(cb.x), t.unwrap_or(cb.y));
            Rect {
                x: left,
                y: top,
                width: finite(r.unwrap_or(cb.x + cb.width) - left),
                height: finite(b.unwrap_or(cb.y + cb.height) - top),
            }
        };
        // The anchor index is built only when a box with `anchor()` or `anchor-size()` is
        // resolved.
        let fallback_anchors = p.node.node.is_some_and(|n| {
            self.styles.position_try_styles(n).is_some_and(|list| {
                list.iter().any(|s| {
                    has_anchor_inset(s)
                        || has_anchor_size(s)
                        || s.position_area != PositionArea::None
                })
            })
        });
        if (has_anchor_inset(&p.node.style)
            || has_anchor_size(&p.node.style)
            || p.node.style.position_area != PositionArea::None
            || fallback_anchors)
            && index.is_none()
            && let ClaimTarget::Box(root) = target
        {
            *index = Some(AnchorIndex::build(root, owner, &self.anchor_work));
        }
        area
    }

    /// Appends the box laid out by [`Self::claim`] to `target` (and the anchor index) and queues
    /// the out-of-flow boxes it passed up.
    #[inline(never)]
    fn claim_take<'b>(
        result: Box<BlockResult<'b>>,
        target: &mut ClaimTarget<'_>,
        queue: &mut ClaimQueue<'b>,
        work: &Cell<usize>,
    ) {
        let BlockResult { layout, abs, .. } = *result;
        if let (Some(idx), ClaimTarget::Box(_)) = (queue.index.as_mut(), &*target) {
            idx.add_subtree(&layout, work);
        }
        match target {
            ClaimTarget::Box(root) => root.children.push(layout),
            ClaimTarget::Children(children) => children.push(layout),
        }
        for q in abs {
            queue.push(q);
        }
    }

    /// CSS 2.1 §10.3.7 and §10.6.4: sizes and places one out-of-flow box against the padding
    /// box `cb` of its containing block. Returns the box and the `fixed` descendants it did not
    /// claim, or `None` past [`MAX_ABS_BOXES`].
    ///
    /// The static position is the margin box's top-left corner as if the box were a block in
    /// flow right after the preceding in-flow siblings (or below the lines of an inline
    /// context); line position, `text-align` and inline position within a line are not
    /// considered.
    pub(crate) fn resolve_abs<'b>(
        &self,
        p: PendingAbs<'b>,
        cb: Rect,
        owner: Option<NodeId>,
        anchors: Option<&AnchorIndex>,
    ) -> Option<Box<BlockResult<'b>>> {
        if self.abs_count.get() >= MAX_ABS_BOXES {
            return None;
        }
        self.abs_count.set(self.abs_count.get() + 1);
        let (base, imcb) = self.layout_abs(&p, cb, owner, anchors);
        // `position-try-fallbacks` are tried out of line: their locals stay off the stack of
        // the nested layout.
        let has_fallbacks = p
            .node
            .node
            .and_then(|n| self.styles.position_try_styles(n))
            .is_some_and(|f| !f.is_empty());
        if !has_fallbacks {
            return Some(base);
        }
        Some(self.position_try(p, cb, owner, anchors, base, imcb))
    }

    /// The out-of-flow box `p` laid out with its own style (see [`Self::resolve_abs`]), with its
    /// inset-modified containing block.
    #[inline(never)]
    fn layout_abs<'b>(
        &self,
        p: &PendingAbs<'b>,
        cb: Rect,
        owner: Option<NodeId>,
        anchors: Option<&AnchorIndex>,
    ) -> (Box<BlockResult<'b>>, Rect) {
        let node = p.node;
        // The geometry is solved out of line: its locals would otherwise stay on the stack
        // through the nested layout, once per level of out-of-flow nesting.
        let (flow, cbk, known_y, vertical, imcb) =
            self.abs_geometry(p, cb, owner, anchors, &node.style);
        let mut base = self.layout_block(
            node,
            cbk,
            known_y.unwrap_or(0.0),
            CollapsedMargin::default(),
            flow,
        );
        adjust_abs_y(&mut base, known_y, &vertical);
        (base, imcb)
    }

    /// `position-try-fallbacks` for the out-of-flow box `p` laid out as `base` (see
    /// [`Self::resolve_abs`]): the first fallback whose margin box fits its inset-modified
    /// containing block, tried in the order of `position-try-order`.
    #[inline(never)]
    fn position_try<'b>(
        &self,
        p: PendingAbs<'b>,
        cb: Rect,
        owner: Option<NodeId>,
        anchors: Option<&AnchorIndex>,
        base: Box<BlockResult<'b>>,
        imcb: Rect,
    ) -> Box<BlockResult<'b>> {
        let node = p.node;
        // The margin box fits the inset-modified containing block (CSS Anchor Positioning 1
        // §6.5).
        let fits = |r: &BlockResult<'_>, area: Rect| -> bool {
            const EPS: f32 = 1e-3;
            let b = r.layout.dimensions.margin_box();
            b.x >= area.x - EPS
                && b.y >= area.y - EPS
                && b.x + b.width <= area.x + area.width + EPS
                && b.y + b.height <= area.y + area.height + EPS
        };
        // `position-try-fallbacks`: try the precomputed fallback styles in order (or by
        // the available space selected by `position-try-order`) until one fits the
        // inset-modified containing block.
        let fallbacks: Vec<SharedStyle> = match node
            .node
            .and_then(|n| self.styles.position_try_styles(n))
            .filter(|f| !f.is_empty())
        {
            Some(f) => f.iter().map(crate::zoom::layout_shared).collect(),
            None => return base,
        };
        let order = node.style.position_try_order;
        // Logical sizes of `position-try-order` use the containing block's writing mode.
        let cb_vertical = owner
            .and_then(|n| self.styles.get(n))
            .is_some_and(|s| s.writing_mode.is_vertical());
        let score = |area: Rect| -> f32 {
            match order {
                lode_css::PositionTryOrder::Normal => 0.0,
                lode_css::PositionTryOrder::MostWidth => area.width,
                lode_css::PositionTryOrder::MostHeight => area.height,
                lode_css::PositionTryOrder::MostBlockSize => {
                    if cb_vertical {
                        area.width
                    } else {
                        area.height
                    }
                }
                lode_css::PositionTryOrder::MostInlineSize => {
                    if cb_vertical {
                        area.height
                    } else {
                        area.width
                    }
                }
            }
        };
        let try_one = |style: &SharedStyle| -> Option<(Box<BlockResult<'b>>, Rect)> {
            if self.position_try_layouts.get() == 0 {
                return None;
            }
            self.position_try_layouts
                .set(self.position_try_layouts.get() - 1);
            let (flow, cbk, known_y, vertical, im) =
                self.abs_geometry(&p, cb, owner, anchors, style);
            let key = node as *const BoxNode as usize;
            self.style_overrides.borrow_mut().push((key, style.clone()));
            let mut res = self.layout_block(
                node,
                cbk,
                known_y.unwrap_or(0.0),
                CollapsedMargin::default(),
                flow,
            );
            self.style_overrides.borrow_mut().pop();
            adjust_abs_y(&mut res, known_y, &vertical);
            Some((res, im))
        };
        if matches!(order, lode_css::PositionTryOrder::Normal) {
            if fits(&base, imcb) {
                return base;
            }
            let mut last = None;
            for style in &fallbacks {
                let Some((res, im)) = try_one(style) else {
                    break;
                };
                if fits(&res, im) {
                    return res;
                }
                last = Some(res);
            }
            return last.unwrap_or(base);
        }
        // Other orders sort the whole position options list (the fallback base styles
        // first, then the fallback options) by the inset-modified containing block size
        // each produces, largest first, stably.
        let mut options: Vec<(usize, f32)> = Vec::with_capacity(fallbacks.len() + 1);
        options.push((0, score(imcb)));
        for (i, style) in fallbacks.iter().enumerate() {
            let (_flow, _cbk, _known, _vert, im) = self.abs_geometry(&p, cb, owner, anchors, style);
            options.push((i + 1, score(im)));
        }
        options.sort_by(|a, b| b.1.total_cmp(&a.1));
        let base_fits = fits(&base, imcb);
        let mut last = None;
        let mut exhausted = false;
        for (i, _) in options {
            if i == 0 {
                if base_fits {
                    return base;
                }
                continue;
            }
            let Some((res, im)) = try_one(&fallbacks[i - 1]) else {
                exhausted = true;
                break;
            };
            if fits(&res, im) {
                return res;
            }
            last = Some(res);
        }
        // Past the layout cap the base layout is used.
        if exhausted {
            return base;
        }
        // None fit: the last fallback tried, else the base layout.
        last.unwrap_or(base)
    }

    /// Resolves `position-area` (CSS Anchor Positioning 1 §3.1) for the positioned box
    /// `style` in the pre-modification containing block `cb`: the default anchor from
    /// `position-anchor` and the region of the position-area grid selected by the
    /// keywords. `None` when the property is `none`, there is no acceptable default
    /// anchor, or no anchors are indexed.
    #[allow(clippy::too_many_arguments)]
    fn resolve_position_area(
        &self,
        style: &ComputedStyle,
        cb: Rect,
        owner: Option<NodeId>,
        anchors: Option<&AnchorIndex>,
        pos_node: Option<NodeId>,
        pos_order: u32,
    ) -> Option<AreaPlacement> {
        let area = &style.position_area;
        if *area == PositionArea::None
            || !matches!(style.position, Position::Absolute | Position::Fixed)
        {
            return None;
        }
        let index = anchors?;
        if index.owner != owner {
            return None;
        }
        let name = style.position_anchor.as_ref()?;
        let anchor = index.find(
            name,
            pos_node,
            pos_order,
            self.doc,
            self.styles,
            &self.anchor_work,
        )?;
        let cb_mode = owner
            .and_then(|n| self.styles.get(n))
            .map_or((WritingMode::HorizontalTb, Direction::Ltr), |s| {
                (s.writing_mode, s.direction)
            });
        let own_mode = (style.writing_mode, style.direction);
        let cb_vertical = cb_mode.0.is_vertical();
        let own_vertical = own_mode.0.is_vertical();
        let (horizontal, vertical) = match area {
            PositionArea::None => return None,
            PositionArea::Physical {
                horizontal,
                vertical,
            } => (
                area_xy_track(*horizontal, AnchorAxis::Horizontal, cb_mode, own_mode),
                area_xy_track(*vertical, AnchorAxis::Vertical, cb_mode, own_mode),
            ),
            PositionArea::Logical { block, inline } => {
                let (ba, ia) = if cb_vertical {
                    (AnchorAxis::Horizontal, AnchorAxis::Vertical)
                } else {
                    (AnchorAxis::Vertical, AnchorAxis::Horizontal)
                };
                let bt = area_logical_track(*block, ba, cb_mode, cb_mode);
                let it = area_logical_track(*inline, ia, cb_mode, cb_mode);
                if ba == AnchorAxis::Horizontal {
                    (bt, it)
                } else {
                    (it, bt)
                }
            }
            PositionArea::SelfLogical { block, inline } => {
                let (ba, ia) = if own_vertical {
                    (AnchorAxis::Horizontal, AnchorAxis::Vertical)
                } else {
                    (AnchorAxis::Vertical, AnchorAxis::Horizontal)
                };
                let bt = area_logical_track(*block, ba, own_mode, cb_mode);
                let it = area_logical_track(*inline, ia, own_mode, cb_mode);
                if ba == AnchorAxis::Horizontal {
                    (bt, it)
                } else {
                    (it, bt)
                }
            }
        };
        let (cb_x0, cb_x1) = (cb.x, cb.x + cb.width);
        let (cb_y0, cb_y1) = (cb.y, cb.y + cb.height);
        let (ax0, ax1) = (anchor.x, anchor.x + anchor.width);
        let (ay0, ay1) = (anchor.y, anchor.y + anchor.height);
        let (x0, x1) = area_interval(
            cb_x0,
            cb_x1,
            ax0,
            ax1,
            AnchorAxis::Horizontal,
            cb_mode,
            horizontal,
        );
        let (y0, y1) = area_interval(
            cb_y0,
            cb_y1,
            ay0,
            ay1,
            AnchorAxis::Vertical,
            cb_mode,
            vertical,
        );
        Some(AreaPlacement {
            rect: Rect {
                x: finite(x0),
                y: finite(y0),
                width: non_negative(finite(x1 - x0)),
                height: non_negative(finite(y1 - y0)),
            },
            anchor,
            horizontal,
            vertical,
            cb_mode,
        })
    }

    /// Resolves one `anchor()` function in the inset `side` of an absolutely positioned box
    /// (CSS Anchor Positioning 1 §3.2.1): the distance that aligns the containing block's
    /// edge with the anchor box's side, or the fallback (a `<length-percentage>` or nested
    /// anchor function, resolved against `side`) when the function is not resolvable (a side
    /// on the other axis, no acceptable anchor, an exhausted budget). `None` when there is no
    /// fallback (the property is `auto`).
    #[allow(clippy::too_many_arguments)]
    fn resolve_anchor(
        &self,
        a: &lode_css::AnchorFunction,
        side: InsetSide,
        cb: Rect,
        base: f32,
        owner: Option<NodeId>,
        anchors: Option<&AnchorIndex>,
        pos_node: Option<NodeId>,
        pos_order: u32,
        pos_style: &ComputedStyle,
    ) -> Option<f32> {
        let vertical = matches!(side, InsetSide::Top | InsetSide::Bottom);
        let r = AnchorResolve {
            cb,
            owner,
            anchors,
            pos_node,
            pos_order,
            pos_style,
            side: Some(side),
            axis: if vertical {
                AnchorAxis::Vertical
            } else {
                AnchorAxis::Horizontal
            },
            base,
            depth: lode_css::MAX_ANCHOR_DEPTH,
        };
        self.resolve_anchor_function(a, r)
    }

    /// Resolves one `anchor()` function against the anchor lookup, or an anchor function
    /// nested in its fallback (CSS Anchor Positioning 1 §3.2.1), with the existing anchor
    /// lookup and work budget. Descending into the fallback consumes one level of
    /// [`MAX_ANCHOR_DEPTH`](lode_css::MAX_ANCHOR_DEPTH).
    fn resolve_anchor_function(
        &self,
        a: &lode_css::AnchorFunction,
        r: AnchorResolve<'_>,
    ) -> Option<f32> {
        if let Some(side) = r.side
            && let Some(v) = self.resolve_anchor_geometry(a, side, r)
        {
            return Some(v);
        }
        if r.depth == 0 {
            return None;
        }
        let fallback = a.fallback.as_ref()?;
        let child = AnchorResolve {
            depth: r.depth - 1,
            ..r
        };
        self.resolve_anchor_value(fallback, child)
    }

    /// The geometry lookup of a resolvable `anchor()` (CSS Anchor Positioning 1 §3.2.1).
    fn resolve_anchor_geometry(
        &self,
        a: &lode_css::AnchorFunction,
        side: InsetSide,
        r: AnchorResolve<'_>,
    ) -> Option<f32> {
        let index = r.anchors?;
        let cb_mode = r
            .owner
            .and_then(|n| self.styles.get(n))
            .map_or((WritingMode::HorizontalTb, Direction::Ltr), |s| {
                (s.writing_mode, s.direction)
            });
        let side_kind = resolve_anchor_side(
            a.side,
            side,
            (r.pos_style.writing_mode, r.pos_style.direction),
            cb_mode,
        );
        let vertical = matches!(side, InsetSide::Top | InsetSide::Bottom);
        match side_kind {
            lode_css::AnchorSide::Top | lode_css::AnchorSide::Bottom if !vertical => {
                return None;
            }
            lode_css::AnchorSide::Left | lode_css::AnchorSide::Right if vertical => {
                return None;
            }
            _ => {}
        }
        if index.owner != r.owner {
            return None;
        }
        // An omitted name uses the default anchor element (`position-anchor`); `auto`
        // has none (the engine has no implicit anchor elements).
        let name = match &a.name {
            Some(name) => name,
            None => r.pos_style.position_anchor.as_ref()?,
        };
        let rect = index.find(
            name,
            r.pos_node,
            r.pos_order,
            self.doc,
            self.styles,
            &self.anchor_work,
        )?;
        let along = |start: f32, size: f32| match side_kind {
            lode_css::AnchorSide::Top | lode_css::AnchorSide::Left => finite(start),
            lode_css::AnchorSide::Bottom | lode_css::AnchorSide::Right => finite(start + size),
            lode_css::AnchorSide::Center => finite(start + size / 2.0),
            lode_css::AnchorSide::Percent(p) => finite(start + p / 100.0 * size),
            _ => finite(start),
        };
        let cb = r.cb;
        let (cbw, cbh) = (non_negative(cb.width), non_negative(cb.height));
        let value = match side {
            InsetSide::Top => along(rect.y, rect.height) - cb.y,
            InsetSide::Bottom => (cb.y + cbh) - along(rect.y, rect.height),
            InsetSide::Left => along(rect.x, rect.width) - cb.x,
            InsetSide::Right => (cb.x + cbw) - along(rect.x, rect.width),
        };
        Some(finite(value))
    }

    /// Resolves one `anchor-size()` function (CSS Anchor Positioning 1 §5.1): the size of
    /// the target anchor element's border box along the requested axis (the physical axis, or
    /// the logical keyword mapped through the containing block's or the positioned box's
    /// writing mode), or `None` when there is no acceptable anchor. There is no axis match
    /// restriction: `width: anchor-size(--foo height)` is valid.
    #[allow(clippy::too_many_arguments)]
    fn resolve_anchor_size(
        &self,
        a: &lode_css::AnchorSizeFunction,
        axis: AnchorAxis,
        owner: Option<NodeId>,
        anchors: Option<&AnchorIndex>,
        pos_node: Option<NodeId>,
        pos_order: u32,
        pos_style: &ComputedStyle,
    ) -> Option<f32> {
        let index = anchors?;
        if index.owner != owner {
            return None;
        }
        let cb_mode = owner
            .and_then(|n| self.styles.get(n))
            .map_or(WritingMode::HorizontalTb, |s| s.writing_mode);
        let own_mode = pos_style.writing_mode;
        let axis = match a.size {
            Some(lode_css::AnchorSize::Width) => AnchorAxis::Horizontal,
            Some(lode_css::AnchorSize::Height) => AnchorAxis::Vertical,
            Some(lode_css::AnchorSize::Block) => logical_axis(cb_mode, false),
            Some(lode_css::AnchorSize::Inline) => logical_axis(cb_mode, true),
            Some(lode_css::AnchorSize::SelfBlock) => logical_axis(own_mode, false),
            Some(lode_css::AnchorSize::SelfInline) => logical_axis(own_mode, true),
            // The omitted keyword is the axis of the property it is used in.
            None => axis,
        };
        // An omitted name uses the default anchor element (`position-anchor`); `auto`
        // has none (the engine has no implicit anchor elements).
        let name = match &a.name {
            Some(name) => name,
            None => pos_style.position_anchor.as_ref()?,
        };
        let rect = index.find(
            name,
            pos_node,
            pos_order,
            self.doc,
            self.styles,
            &self.anchor_work,
        )?;
        Some(finite(match axis {
            AnchorAxis::Horizontal => rect.width,
            AnchorAxis::Vertical => rect.height,
        }))
    }

    /// Resolves one `anchor-size()` function including a nested fallback, consuming one level
    /// of [`MAX_ANCHOR_DEPTH`](lode_css::MAX_ANCHOR_DEPTH) when the fallback is used.
    fn resolve_anchor_size_function(
        &self,
        a: &lode_css::AnchorSizeFunction,
        r: AnchorResolve<'_>,
    ) -> Option<f32> {
        if let Some(px) = self.resolve_anchor_size(
            a,
            r.axis,
            r.owner,
            r.anchors,
            r.pos_node,
            r.pos_order,
            r.pos_style,
        ) {
            return Some(px);
        }
        if r.depth == 0 {
            return None;
        }
        let fallback = a.fallback.as_ref()?;
        let child = AnchorResolve {
            depth: r.depth - 1,
            ..r
        };
        self.resolve_anchor_value(fallback, child)
    }

    /// Resolves an anchor-function fallback value (CSS Anchor Positioning 1 §3.1, §5.1): a
    /// `<length-percentage>` (with any math-function anchor terms looked up or replaced by
    /// their fallbacks) or a nested `anchor()` / `anchor-size()` function. `None` when it is
    /// `auto` or contains a nested function with no fallback.
    fn resolve_anchor_value(&self, v: &LengthPercentageAuto, r: AnchorResolve<'_>) -> Option<f32> {
        match v {
            LengthPercentageAuto::Px(px) => Some(finite(*px)),
            LengthPercentageAuto::Percent(p) => Some(finite(p / 100.0 * r.base)),
            LengthPercentageAuto::Auto => None,
            LengthPercentageAuto::Anchor(a) => self.resolve_anchor_function(a, r),
            LengthPercentageAuto::AnchorSize(a) => self.resolve_anchor_size_function(a, r),
            LengthPercentageAuto::Calc(c) if c.has_anchors() => {
                let terms: Vec<(f32, f32)> = c
                    .anchors
                    .iter()
                    .map(|t| {
                        let px = match t {
                            lode_css::AnchorTerm::Anchor(a) => self.resolve_anchor_function(a, r),
                            lode_css::AnchorTerm::AnchorSize(a) => {
                                self.resolve_anchor_size_function(a, r)
                            }
                        };
                        (px.unwrap_or(0.0), 0.0)
                    })
                    .collect();
                let resolved = c.with_anchor_terms(&terms);
                resolve_fallback(&resolved, Some(r.base))
            }
            LengthPercentageAuto::Calc(c) => Some(finite(c.resolve(r.base))),
        }
    }

    /// Resolves the anchor functions (`anchor()` in insets and `anchor-size()` in the sizing,
    /// margin and inset properties, directly and inside math functions) of `style` against
    /// the anchors of this containing block (CSS Anchor Positioning 1 §3.1, §5.1), returning
    /// a copy with each replaced by its length, its fallback (a nested anchor function is
    /// resolved recursively with the same lookup and work budget), or the property's initial
    /// value (`auto` for sizes and insets, `0` for margins) when it has no fallback. `None`
    /// when `style` has no anchor function.
    #[allow(clippy::too_many_arguments)]
    fn resolved_anchor_sizes(
        &self,
        style: &ComputedStyle,
        owner: Option<NodeId>,
        anchors: Option<&AnchorIndex>,
        pos_node: Option<NodeId>,
        pos_order: u32,
        cb: Rect,
    ) -> Option<ComputedStyle> {
        if !has_anchor_size(style) && !has_anchor_inset_value(style) {
            return None;
        }
        let mut s = style.clone();
        let cbw = non_negative(cb.width);
        let cbh = non_negative(cb.height);
        let base_ctx = AnchorResolve {
            cb,
            owner,
            anchors,
            pos_node,
            pos_order,
            pos_style: style,
            side: None,
            axis: AnchorAxis::Horizontal,
            base: cbw,
            depth: lode_css::MAX_ANCHOR_DEPTH,
        };
        let resolve = |v: &LengthPercentageAuto,
                       axis: AnchorAxis,
                       side: Option<InsetSide>,
                       base: f32,
                       initial: LengthPercentageAuto|
         -> LengthPercentageAuto {
            let is_anchor = match v {
                LengthPercentageAuto::Anchor(_) | LengthPercentageAuto::AnchorSize(_) => true,
                LengthPercentageAuto::Calc(c) => c.has_anchors(),
                _ => false,
            };
            if !is_anchor {
                return v.clone();
            }
            let r = AnchorResolve {
                axis,
                side,
                base,
                ..base_ctx
            };
            match self.resolve_anchor_value(v, r) {
                Some(px) => LengthPercentageAuto::Px(px),
                None => initial,
            }
        };
        let zero = || LengthPercentageAuto::Px(0.0);
        s.margin.top = resolve(&style.margin.top, AnchorAxis::Vertical, None, cbw, zero());
        s.margin.right = resolve(
            &style.margin.right,
            AnchorAxis::Horizontal,
            None,
            cbw,
            zero(),
        );
        s.margin.bottom = resolve(
            &style.margin.bottom,
            AnchorAxis::Vertical,
            None,
            cbw,
            zero(),
        );
        s.margin.left = resolve(
            &style.margin.left,
            AnchorAxis::Horizontal,
            None,
            cbw,
            zero(),
        );
        s.width = resolve(
            &style.width,
            AnchorAxis::Horizontal,
            None,
            cbw,
            LengthPercentageAuto::Auto,
        );
        s.height = resolve(
            &style.height,
            AnchorAxis::Vertical,
            None,
            cbh,
            LengthPercentageAuto::Auto,
        );
        s.min_width = resolve(
            &style.min_width,
            AnchorAxis::Horizontal,
            None,
            cbw,
            LengthPercentageAuto::Auto,
        );
        s.max_width = resolve(
            &style.max_width,
            AnchorAxis::Horizontal,
            None,
            cbw,
            LengthPercentageAuto::Auto,
        );
        s.min_height = resolve(
            &style.min_height,
            AnchorAxis::Vertical,
            None,
            cbh,
            LengthPercentageAuto::Auto,
        );
        s.max_height = resolve(
            &style.max_height,
            AnchorAxis::Vertical,
            None,
            cbh,
            LengthPercentageAuto::Auto,
        );
        // Inset properties take `anchor()` and `anchor-size()` (CSS Anchor Positioning 1
        // §3.1, §5.1); an unresolvable one without a fallback is the initial `auto`, leaving
        // the side to the ordinary inset resolution.
        s.inset.top = resolve(
            &style.inset.top,
            AnchorAxis::Vertical,
            Some(InsetSide::Top),
            cbh,
            LengthPercentageAuto::Auto,
        );
        s.inset.right = resolve(
            &style.inset.right,
            AnchorAxis::Horizontal,
            Some(InsetSide::Right),
            cbw,
            LengthPercentageAuto::Auto,
        );
        s.inset.bottom = resolve(
            &style.inset.bottom,
            AnchorAxis::Vertical,
            Some(InsetSide::Bottom),
            cbh,
            LengthPercentageAuto::Auto,
        );
        s.inset.left = resolve(
            &style.inset.left,
            AnchorAxis::Horizontal,
            Some(InsetSide::Left),
            cbw,
            LengthPercentageAuto::Auto,
        );
        Some(s)
    }

    /// The used horizontal geometry, the known top (if any) and the vertical placement of the
    /// out-of-flow box `p` in the containing block `cb` (see [`Self::resolve_abs`]).
    #[inline(never)]
    fn abs_geometry(
        &self,
        p: &PendingAbs<'_>,
        cb: Rect,
        owner: Option<NodeId>,
        anchors: Option<&AnchorIndex>,
        own: &ComputedStyle,
    ) -> (Flow, ContainingBlock, Option<f32>, AbsVertical, Rect) {
        let node = p.node;
        let pos_node = p.node.node;
        let pos_order = p.node.order.key;
        let pa = self.resolve_position_area(own, cb, owner, anchors, pos_node, pos_order);
        let cb = pa.as_ref().map_or(cb, |a| a.rect);
        let resolved = self.resolved_anchor_sizes(own, owner, anchors, pos_node, pos_order, cb);
        let style: &ComputedStyle = match &resolved {
            Some(s) => s,
            None => own,
        };
        let (cbw, cbh) = (non_negative(cb.width), non_negative(cb.height));
        let pl = resolve_lp(&style.padding.left, cbw);
        let pr = resolve_lp(&style.padding.right, cbw);
        let pt = resolve_lp(&style.padding.top, cbw);
        let pb = resolve_lp(&style.padding.bottom, cbw);
        let bw = style.border_width;
        let hedges = pl + pr + non_negative(bw.left) + non_negative(bw.right);
        let vedges = pt + pb + non_negative(bw.top) + non_negative(bw.bottom);
        let (mut ml, mut mr, mut mt, mut mb) = (
            resolve_margin(&style.margin.left, cbw),
            resolve_margin(&style.margin.right, cbw),
            resolve_margin(&style.margin.top, cbw),
            resolve_margin(&style.margin.bottom, cbw),
        );
        let resolve_in = |v: &LengthPercentageAuto, side: InsetSide, base: f32| -> Option<f32> {
            match v {
                LengthPercentageAuto::Anchor(a) => self.resolve_anchor(
                    a, side, cb, base, owner, anchors, pos_node, pos_order, style,
                ),
                _ => resolve_inset(v, Some(base)),
            }
        };
        let (mut left, mut right) = (
            resolve_in(&style.inset.left, InsetSide::Left, cbw),
            resolve_in(&style.inset.right, InsetSide::Right, cbw),
        );
        let (mut top, mut bottom) = (
            resolve_in(&style.inset.top, InsetSide::Top, cbh),
            resolve_in(&style.inset.bottom, InsetSide::Bottom, cbh),
        );
        let auto_l = matches!(style.inset.left, LengthPercentageAuto::Auto);
        let auto_r = matches!(style.inset.right, LengthPercentageAuto::Auto);
        let auto_t = matches!(style.inset.top, LengthPercentageAuto::Auto);
        let auto_b = matches!(style.inset.bottom, LengthPercentageAuto::Auto);
        if pa.is_some() {
            // CSS Anchor Positioning 1 §3.1: auto insets and margins resolve to 0.
            left = Some(left.unwrap_or(0.0));
            right = Some(right.unwrap_or(0.0));
            top = Some(top.unwrap_or(0.0));
            bottom = Some(bottom.unwrap_or(0.0));
            ml = Some(ml.unwrap_or(0.0));
            mr = Some(mr.unwrap_or(0.0));
            mt = Some(mt.unwrap_or(0.0));
            mb = Some(mb.unwrap_or(0.0));
        }
        // The inset-modified containing block (CSS Position 3 §3.5): the containing
        // block reduced by the insets, auto insets treated as zero for fallback sizing.
        let mut imcb = cb;
        if let Some(l) = left {
            imcb.x = finite(imcb.x + l);
            imcb.width = finite(imcb.width - l);
        }
        if let Some(r) = right {
            imcb.width = finite(imcb.width - r);
        }
        if let Some(t) = top {
            imcb.y = finite(imcb.y + t);
            imcb.height = finite(imcb.height - t);
        }
        if let Some(b) = bottom {
            imcb.height = finite(imcb.height - b);
        }
        imcb.width = non_negative(imcb.width);
        imcb.height = non_negative(imcb.height);
        let k = &style.size_keywords;
        let static_left = finite(p.x - cb.x);
        // The margin-box areas a `stretch` keyword fills: the containing block's padding box
        // between the insets, or from the static position to its far edge (CSS Sizing 4 §4.2).
        // A static position aligned in a flex or grid container's rectangle uses the padding box
        // itself (the WPT `stretch*-size-001` expectations for grid containers).
        let stretch_w_base = match (left, right) {
            (Some(l), Some(r)) => non_negative(finite(cbw - l - r)),
            (Some(l), None) => non_negative(finite(cbw - l)),
            (None, Some(r)) => non_negative(finite(cbw - r)),
            (None, None) if p.align.is_some() => cbw,
            (None, None) => non_negative(finite(cbw - static_left)),
        };
        let stretch_v_base = match (top, bottom) {
            (Some(t), Some(b)) => non_negative(finite(cbh - t - b)),
            (Some(t), None) => non_negative(finite(cbh - t)),
            (None, Some(b)) => non_negative(finite(cbh - b)),
            (None, None) if p.align.is_some() => cbh,
            (None, None) => non_negative(finite(cb.y + cbh - p.y)),
        };
        let vsz = |v: &LengthPercentageAuto| content_size(v, Some(cbh), vedges, style.box_sizing);
        let vrest = mt.unwrap_or(0.0) + mb.unwrap_or(0.0) + vedges;
        let v_stretch = |kw: &SizeKeyword| -> Option<f32> {
            let base = match *kw {
                SizeKeyword::Stretch => stretch_v_base,
                SizeKeyword::StretchLp(ref l) => {
                    content_size(&lp_to_lpa(l), Some(cbh), 0.0, BoxSizing::ContentBox)?
                }
                _ => return None,
            };
            Some(non_negative(finite(base - vrest)))
        };
        let min_h = v_stretch(&k.min_height)
            .or_else(|| vsz(&style.min_height))
            .unwrap_or(0.0);
        let max_h = v_stretch(&k.max_height).or_else(|| vsz(&style.max_height));
        let clamp_h = |h: f32| finite(max_h.map_or(h, |m| h.min(m)).max(min_h));
        let height_kw = style.size_keywords.height.is_intrinsic()
            || matches!(k.height, SizeKeyword::Stretch | SizeKeyword::StretchLp(_));
        let explicit_h = v_stretch(&k.height).or_else(|| vsz(&style.height));
        let align = pa.as_ref().map(|a| {
            let h_center = a.anchor.x + a.anchor.width / 2.0;
            let v_center = a.anchor.y + a.anchor.height / 2.0;
            (
                area_align_axis(
                    style,
                    AnchorAxis::Horizontal,
                    a.horizontal,
                    a.cb_mode,
                    auto_l,
                    auto_r,
                    h_center,
                ),
                area_align_axis(
                    style,
                    AnchorAxis::Vertical,
                    a.vertical,
                    a.cb_mode,
                    auto_t,
                    auto_b,
                    v_center,
                ),
            )
        });
        // Between two offsets `justify-self` and `align-self` place the box in the space they
        // leave (CSS Position 3 §4.1, §4.3), and then an `auto` size is not stretched. A table
        // never is. The axes are the containing block's, the box's own writing mode is used for
        // `self-start` / `self-end`.
        let cb_style = owner.and_then(|n| self.styles.get(n));
        let cb_mode = cb_style.map_or((WritingMode::HorizontalTb, Direction::Ltr), |s| {
            (s.writing_mode, s.direction)
        });
        let rtl = cb_mode.1 == Direction::Rtl;
        // An explicit anchor-center also works without a position-area.
        // Look up the scoped anchor once. Leave the other axis on its normal
        // static/inset path and defer vertical alignment until height is known.
        let (inline, block) = (style.justify_self, style.align_self);
        let (horizontal, vertical) = if cb_mode.0.is_vertical() {
            (block, inline)
        } else {
            (inline, block)
        };
        let own_mode = (style.writing_mode, style.direction);
        let centered = Some(AlignItems::AnchorCenter);
        let anchor = if pa.is_none() && (horizontal == centered || vertical == centered) {
            anchors.filter(|idx| idx.owner == owner).and_then(|idx| {
                idx.find(
                    style.position_anchor.as_ref()?,
                    pos_node,
                    pos_order,
                    self.doc,
                    self.styles,
                    &self.anchor_work,
                )
            })
        } else {
            None
        };
        let cx = anchor
            .filter(|_| horizontal == centered)
            .map(|r| r.x + r.width / 2.);
        let cy = anchor
            .filter(|_| vertical == centered)
            .map(|r| r.y + r.height / 2.);
        let is_table = matches!(style.display, Display::Table | Display::InlineTable);
        let own_h = (pa.is_none() && left.is_some() && right.is_some())
            .then(|| {
                abs_alignment(
                    horizontal,
                    is_table,
                    AnchorAxis::Horizontal,
                    cb_mode,
                    own_mode,
                )
            })
            .flatten();
        let own_v = (pa.is_none() && top.is_some() && bottom.is_some())
            .then(|| abs_alignment(vertical, is_table, AnchorAxis::Vertical, cb_mode, own_mode))
            .flatten();
        let stretch_h = matches!(align, Some((AreaAlign::Stretch, _)));
        let stretch_v = matches!(align, Some((_, AreaAlign::Stretch)));
        let (ins_l, ins_r) = (left.unwrap_or(0.0), right.unwrap_or(0.0));

        // Horizontal (§10.3.7, with the §10.4 min/max re-runs).
        let wsz = |v| content_size(v, Some(cbw), hedges, style.box_sizing);
        let intrinsic: Option<Intrinsic> = (k.width.is_intrinsic()
            || k.min_width.is_intrinsic()
            || k.max_width.is_intrinsic()
            || (wsz(&style.width).is_none()
                && (own_h.is_some() || !(left.is_some() && right.is_some())))
            || (pa.is_some() && !stretch_h && wsz(&style.width).is_none()))
        .then(|| self.box_intrinsic(node));
        // The room a shrink-to-fit width may take at a static position that is aligned in a
        // rectangle (a flex or grid container's child): to the containing block's edge on the side the
        // box is aligned to, twice the nearer side when it is centred.
        let static_room = p.align.map(|a| {
            let (lo, hi) = (a.rect.x - cb.x, a.rect.x - cb.x + a.rect.width);
            if a.x <= 0.0 {
                cbw - lo
            } else if a.x >= 1.0 {
                hi
            } else {
                let mid = (lo + hi) / 2.0;
                2.0 * mid.min(cbw - mid)
            }
        });
        // The room a `fit-content` size keyword may take: what the offsets leave.
        let keyword_avail = || {
            let rest = ml.unwrap_or(0.0) + mr.unwrap_or(0.0) + hedges;
            non_negative(match (left, right) {
                (Some(l), Some(r)) => cbw - l - r - rest,
                (Some(l), None) => cbw - l - rest,
                (None, Some(r)) => cbw - r - rest,
                (None, None) => static_room.unwrap_or(cbw - static_left) - rest,
            })
        };
        let abs_margins = ml.unwrap_or(0.0) + mr.unwrap_or(0.0);
        let keyword = |kw: &SizeKeyword| {
            // The stretch-fit keywords do not use the content measure.
            let c = match kw {
                SizeKeyword::Stretch | SizeKeyword::StretchLp(_) => Intrinsic::default(),
                _ => intrinsic?,
            };
            // `stretch` fills the inset/static-position area; the other keywords use the space
            // the offsets leave.
            let avail = match kw {
                SizeKeyword::Stretch => non_negative(finite(stretch_w_base - abs_margins - hedges)),
                _ => keyword_avail(),
            };
            keyword_width(
                kw,
                c,
                Some(avail),
                Some(cbw),
                hedges,
                abs_margins,
                style.box_sizing,
            )
        };
        let width_value = wsz(&style.width).or_else(|| keyword(&k.width));
        let shrink = |available: f32| {
            let a = non_negative(available);
            intrinsic.map_or(a, |c| c.min.max(a).min(c.max))
        };
        // (left, width, margin-left, margin-right) for a tentative width.
        let solve_h = |width: Option<f32>| -> (f32, f32, f32, f32) {
            if let (Some(l), Some(w), Some(r)) = (left, width, right) {
                let free = cbw - l - r - w - hedges;
                let (ml, mr) = match (ml, mr) {
                    (None, None) if free >= 0.0 => (free / 2.0, free / 2.0),
                    // Negative: the margin on the start side is zero.
                    (None, None) if rtl => (free, 0.0),
                    (None, None) => (0.0, free),
                    (None, Some(mr)) => (free - mr, mr),
                    (Some(ml), None) => (ml, free - ml),
                    // Over-constrained: `right` is ignored.
                    (Some(ml), Some(mr)) => (ml, mr),
                };
                return (l, w, ml, mr);
            }
            let (ml, mr) = (ml.unwrap_or(0.0), mr.unwrap_or(0.0));
            let rest = ml + mr + hedges;
            match (left, width, right) {
                (None, None, None) => {
                    let l = static_left;
                    (l, shrink(static_room.unwrap_or(cbw - l) - rest), ml, mr)
                }
                (None, None, Some(r)) => {
                    let w = shrink(cbw - r - rest);
                    (cbw - r - w - rest, w, ml, mr)
                }
                (None, Some(w), None) => (static_left, w, ml, mr),
                (Some(l), None, None) => (l, shrink(cbw - l - rest), ml, mr),
                (None, Some(w), Some(r)) => (cbw - r - w - rest, w, ml, mr),
                (Some(l), None, Some(r)) => (l, non_negative(cbw - l - r - rest), ml, mr),
                (Some(l), Some(w), None) => (l, w, ml, mr),
                // Handled above.
                (Some(l), Some(w), Some(_)) => (l, w, ml, mr),
            }
        };
        // An `auto` height is stretched between two offsets, but not that of a box with an
        // `aspect-ratio`, whose height follows from its width: unless the width is `auto` and not
        // stretched itself.
        let has_ratio = style.aspect_ratio.is_some() && !is_table;
        let inset_v = top.is_some() && bottom.is_some();
        let height_leads = !(left.is_some() && right.is_some());
        let height_leads = width_value.is_none() && height_leads && inset_v;
        let ratio_r = style.aspect_ratio.filter(|r| r.is_finite() && *r > 0.0);
        let ratio_width = if width_value.is_some() || !has_ratio {
            None
        } else {
            let offsets = top.unwrap_or(0.0) + bottom.unwrap_or(0.0);
            let rest = offsets + mt.unwrap_or(0.0) + mb.unwrap_or(0.0) + vedges;
            let room = (height_leads && !height_kw).then(|| non_negative(cbh - rest));
            let h = explicit_h.or(room).map(clamp_h);
            match (h, ratio_r) {
                (Some(h), Some(r)) => Some(crate::aspect::width_from_height(
                    r,
                    h,
                    hedges,
                    vedges,
                    crate::aspect::ratio_box(style),
                )),
                _ => None,
            }
        };
        // An out-of-flow replaced box takes its width as an inline replaced box does
        // (CSS 2.2 §10.3.8 step 1, §10.3.2), not from the equation of §10.3.7: an `auto`
        // width is the natural width even when `left` and `right` are both set, and the
        // over-constrained offsets then resolve around it (steps 3 to 6).
        let replaced_size = node.replaced().and_then(|r| {
            // A form control (a "semi-replaced" element) keeps the equation of §10.3.7: its
            // `auto` width stretches or shrinks between the offsets, and one without an
            // intrinsic width would otherwise collapse to nothing.
            r.control.is_none().then(|| {
                let nat = r.natural(style);
                crate::replaced::used_size_placed(
                    style,
                    nat,
                    Some(cbw),
                    Some(cbh),
                    Some(keyword_avail()),
                    stretch_w_base,
                    stretch_v_base,
                )
            })
        });
        let replaced_width = replaced_size.map(|s| s.0);
        // The min/max block size transfers through an `aspect-ratio` to the inline size when
        // that is `auto` (CSS Box Sizing 4 §7.2).
        let transfer = if has_ratio
            && width_value.is_none()
            && ratio_width.is_none()
            && replaced_size.is_none()
        {
            ratio_r.map(|r| {
                let min_w = finite(min_h * r);
                let max_w = max_h.filter(|m| *m < MAX_COORD).map(|m| finite(m * r));
                (min_w, max_w)
            })
        } else {
            None
        };
        let fit_width = ((pa.is_some() && !stretch_h || own_h.is_some()) && width_value.is_none())
            .then(|| shrink(cbw - ins_l - ins_r - ml.unwrap_or(0.0) - mr.unwrap_or(0.0) - hedges));
        let inset_both = left.is_some() && right.is_some();
        let auto_margins = (ml.is_none() || mr.is_none(), mt.is_none() || mb.is_none());
        let mut solved = solve_h(replaced_width.or(ratio_width).or(width_value).or(fit_width));
        if let Some(mut max) = wsz(&style.max_width).or_else(|| keyword(&k.max_width)) {
            if let Some((_, Some(tm))) = transfer {
                max = max.min(tm);
            }
            if solved.1 > max {
                solved = solve_h(Some(max));
            }
        }
        let mut min = wsz(&style.min_width)
            .or_else(|| keyword(&k.min_width))
            .unwrap_or(0.0);
        if let Some((tm, _)) = transfer {
            min = min.max(tm);
        }
        if solved.1 < min {
            solved = solve_h(Some(min));
        }
        let (mut left, width, ml, mr) = solved;
        if let Some((ah, _)) = &align {
            match ah {
                AreaAlign::Stretch => {}
                AreaAlign::Fraction(f) => {
                    let free = cbw - ins_l - ins_r - hedges - ml - mr - width;
                    left = finite(ins_l + f * free);
                }
                AreaAlign::AnchorCenter(cx) => {
                    let mw = ml + hedges + width + mr;
                    left = finite(cx - cb.x - mw / 2.0);
                }
            }
        }
        // Both offsets are set: what is left over goes to the end side, or as the box's
        // `justify-self` / `align-self` has it (CSS Position 3 §4.3). With no free space the box
        // starts, as the overflow rules are resolved by the next step of alignment.
        if pa.is_none() && inset_both && !auto_margins.0 {
            let free = cbw - ins_l - ins_r - hedges - ml - mr - width;
            let start = axis_start(AnchorAxis::Horizontal, cb_mode);
            let f = own_h.filter(|_| free > 0.0).unwrap_or(start);
            left = finite(ins_l + f * free);
        }
        // The static position of a flex or grid container's child: aligned in the container's
        // content box (Flexbox §4.1, Grid §9.2).
        if pa.is_none()
            && let Some(a) = p.align
            && style.inset.left == LengthPercentageAuto::Auto
            && style.inset.right == LengthPercentageAuto::Auto
        {
            let free = a.rect.width - (ml + mr + width + hedges);
            left = finite(a.rect.x - cb.x + a.x * free);
        }

        if let Some(center) = cx {
            left = finite(center - cb.x - (ml + hedges + width + mr) / 2.);
        }

        // Vertical (§10.6.4).
        // A `height` keyword is a preferred size of its own (the content's block size, see
        // [`Geometry::keyword_height`], or the stretch-fit area for `stretch`), not `auto`: it
        // is not stretched between two offsets and no `aspect-ratio` derives it.
        let mut height = explicit_h.map(clamp_h);
        // Like the width: the height of a replaced box is its own, also between two offsets
        // (CSS 2.2 §10.6.5).
        if height.is_none()
            && let Some(rh) = replaced_size.map(|s| s.1)
        {
            height = Some(clamp_h(rh));
        }
        if height.is_none()
            && replaced_width.is_some()
            && let Some(r) = node.replaced()
        {
            let nat = r.natural(style);
            height = Some(clamp_h(crate::replaced::height_for_width(
                style,
                nat,
                width,
                Some(cbw),
                Some(cbh),
            )));
        }
        // An auto height that is not stretched between two offsets follows from the used width.
        if height.is_none() && !height_kw && !height_leads {
            height =
                crate::aspect::abs_height_from_width(style, width, hedges, vedges).map(clamp_h);
        }
        if let (None, Some(t), Some(bt)) = (height, top, bottom)
            && !height_kw
            && !is_table
            && own_v.is_none()
            && (pa.is_none() || stretch_v)
        {
            // Auto height between two offsets stretches to fill the containing block
            // (or the position-area with `align-self: stretch`).
            let rest = t + bt + mt.unwrap_or(0.0) + mb.unwrap_or(0.0) + vedges;
            height = Some(clamp_h(non_negative(cbh - rest)));
        }
        let between = top.is_some() && bottom.is_some();
        let late =
            (between && auto_margins.1 && height.is_none()).then_some((mt.is_none(), mb.is_none()));
        let (mt, mb) = match (top, height, bottom) {
            (Some(t), Some(hgt), Some(bt)) => {
                AbsVertical::solve_margins(cbh - t - bt - hgt - vedges, mt, mb)
            }
            _ => (mt.unwrap_or(0.0), mb.unwrap_or(0.0)),
        };
        let own_area = own_v.filter(|_| !auto_margins.1).map(AreaAlign::Fraction);
        let vertical = AbsVertical {
            top,
            bottom,
            cb_y: cb.y,
            cb_height: cbh,
            margins: (mt, mb),
            auto_margins: late,
            vedges,
            align: p.align,
            area: cy
                .map(AreaAlign::AnchorCenter)
                .or_else(|| align.as_ref().map(|(_, v)| *v))
                .or(own_area),
            static_y: p.y,
        };
        let needs_height = p.align.is_some_and(|a| a.y != 0.0) && top.is_none() && bottom.is_none();
        let known = late.is_none()
            && (pa.is_none() && own_v.is_none() && cy.is_none() || height.is_some())
            && (top.is_some() || bottom.is_none() || height.is_some())
            && (height.is_some() || !needs_height);
        let known_y = known.then(|| finite(cb.y + vertical.margin_top(height.unwrap_or(0.0))));
        let flow = Flow::Abs(AbsFlow {
            x: finite(cb.x + left),
            width,
            margin_h: (ml, mr),
            margin_v: (mt, mb),
            height,
        });
        let cbk = ContainingBlock {
            x: cb.x,
            width: cbw,
            height: Some(cbh),
            rtl: false,
            justify_items: AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        (flow, cbk, known_y, vertical, imcb)
    }

    /// Makes room for the line of the marker of the list item `b`, which has no line of its own.
    #[inline(never)]
    fn marker_line(&self, b: &BoxNode, y: f32, st: &mut Flowed<'_>) {
        let top = match st.content_y {
            Some(top) => top,
            None => {
                let top = finite(y + std::mem::take(&mut st.pending).resolve());
                (st.content_y, st.cursor) = (Some(top), top);
                top
            }
        };
        let line = vertical_metrics(self.text, &self.style_of(b));
        let bottom = finite(top + line.above + line.below);
        if st.cursor < bottom {
            (st.cursor, st.pending) = (bottom, CollapsedMargin::default());
        }
        let baseline = Some(finite(top + line.above));
        st.first_baseline = baseline;
        st.baseline = st.baseline.or(baseline);
        st.last_baseline = st.last_baseline.or(baseline);
        st.has_content = true;
    }

    /// The positioned marker of a list item: on the first line's baseline, or
    /// as if a line started at the top of the content box.
    fn marker(
        &self,
        b: &BoxNode,
        dims: &Dimensions,
        first_baseline: Option<f32>,
    ) -> Option<ListMarker> {
        let Some(BoxExtra::Marker(spec, ms)) = b.extra.as_deref() else {
            return None;
        };
        let baseline = first_baseline.unwrap_or_else(|| {
            finite(dims.content.y + vertical_metrics(self.text, &self.style_of(b)).above)
        });
        let own = self.style_of(b);
        let style = ms.as_deref().unwrap_or(&own);
        // The marker is on the inline-start side: the right of the content box when the item
        // is right to left.
        let rtl = self.style_of(b).direction == lode_css::Direction::Rtl;
        let edge = if rtl {
            dims.content.x + dims.content.width
        } else {
            dims.content.x
        };
        place_marker(
            self.text,
            b.node,
            style,
            spec,
            (finite(edge), rtl),
            baseline,
            self.images,
        )
    }
}

/// An inset (`top`/`right`/`bottom`/`left`) in px; `None` for `auto`, and for a percentage
/// (or `calc()` with one) of an indefinite basis, which computes to `auto`.
pub(crate) fn resolve_inset(v: &LengthPercentageAuto, base: Option<f32>) -> Option<f32> {
    match *v {
        LengthPercentageAuto::Px(px) => Some(finite(px)),
        LengthPercentageAuto::Percent(p) => base.map(|b| finite(p / 100.0 * b)),
        LengthPercentageAuto::Calc(ref c) => resolve_calc_px(c, base),
        // Where no anchor context is available (a relatively positioned or sticky box, a
        // containing block established by an inline, or a box that is not absolutely
        // positioned), `anchor()` is unresolvable: its fallback applies, else it is `auto`
        // (CSS Anchor Positioning 1 §3.2.1).
        LengthPercentageAuto::Anchor(ref a) => {
            a.fallback.as_ref().and_then(|f| resolve_fallback(f, base))
        }
        LengthPercentageAuto::AnchorSize(ref a) => {
            a.fallback.as_ref().and_then(|f| resolve_fallback(f, base))
        }
        LengthPercentageAuto::Auto => None,
    }
}

/// The offset of a relatively positioned box (CSS 2.1 §9.4.3). `left` and `right` resolve
/// against the containing block's width, `top` and `bottom` against its height (`auto` when
/// that is indefinite). Both set: `left` wins (`direction` is always `ltr`) and `top` wins.
/// Only one set: `right` moves the box by `-right`, `bottom` by `-bottom`.
pub(crate) fn relative_offset(style: &ComputedStyle, cb: ContainingBlock) -> (f32, f32) {
    inset_offset(&style.inset, cb)
}

/// [`relative_offset`] for a bare `inset` (the resolved offsets a block hoisted out of
/// `position: relative` inline content inherits from the inline elements around it).
pub(crate) fn inset_offset(
    inset: &lode_css::Edges<LengthPercentageAuto>,
    cb: ContainingBlock,
) -> (f32, f32) {
    let axis = |start: &LengthPercentageAuto, end: &LengthPercentageAuto, base: Option<f32>| match (
        resolve_inset(start, base),
        resolve_inset(end, base),
    ) {
        (Some(s), _) => s,
        (None, Some(e)) => -e,
        (None, None) => 0.0,
    };
    (
        axis(&inset.left, &inset.right, Some(cb.width)),
        axis(&inset.top, &inset.bottom, cb.height),
    )
}

/// Moves `b` by the cumulative offset of the `position: relative` inline elements it was
/// hoisted out of (see [`crate::box_gen::BoxNode::inline_relative`]), resolved against `cb`.
fn apply_inline_relative(
    b: &mut LayoutBox,
    inline_relative: Option<&[lode_css::Edges<LengthPercentageAuto>]>,
    cb: ContainingBlock,
) {
    let Some(insets) = inline_relative else {
        return;
    };
    let (mut dx, mut dy) = (0.0f32, 0.0f32);
    for inset in insets {
        let (x, y) = inset_offset(inset, cb);
        dx = finite(dx + x);
        dy = finite(dy + y);
    }
    if dx != 0.0 || dy != 0.0 {
        translate(b, dx, dy);
    }
}

/// Moves a `position: relative` box with its whole subtree by its offset. A no-op otherwise.
#[inline(never)]
pub(crate) fn apply_relative(b: &mut LayoutBox, cb: ContainingBlock) {
    if b.style.position == Position::Relative {
        let (dx, dy) = relative_offset(&b.style, cb);
        if dx != 0.0 || dy != 0.0 {
            translate(b, dx, dy);
        }
    }
}

fn dimensions(g: &Geometry, border_y: f32, height: f32) -> Dimensions {
    let (h, padding, border, margin) = (&g.h, (g.pt, g.pb), (g.bt, g.bb), (g.mt, g.mb));
    Dimensions {
        content: Rect {
            x: h.content_x,
            y: border_y + border.0 + padding.0,
            width: h.width,
            height,
        },
        padding: EdgeSizes {
            top: padding.0,
            right: h.padding.1,
            bottom: padding.1,
            left: h.padding.0,
        },
        border: EdgeSizes {
            top: border.0,
            right: h.border.1,
            bottom: border.1,
            left: h.border.0,
        },
        margin: EdgeSizes {
            top: margin.0,
            right: h.margin.1,
            bottom: margin.1,
            left: h.margin.0,
        },
    }
}

#[cfg(test)]
mod initial_tests {
    use super::*;

    fn float(side: Float, x: f32, width: f32, top: f32, bottom: f32) -> FloatRect {
        FloatRect {
            side,
            x,
            width,
            top,
            bottom,
            shape: None,
        }
    }

    #[test]
    fn initial_letter_shifts_inward_or_down_to_clear_floats() {
        // A float on the cap's own side pushes it inward past the float's margin box.
        let mut f = Floats::default();
        f.push(float(Float::Left, 10.0, 20.0, 0.0, 40.0));
        assert_eq!(
            f.place_initial(Float::Left, 0.0, 0.0, 15.0, 30.0),
            (30.0, 0.0)
        );
        // A float on the other side cannot be passed by shifting inward: the cap goes below it.
        let mut f = Floats::default();
        f.push(float(Float::Right, 10.0, 20.0, 0.0, 40.0));
        assert_eq!(
            f.place_initial(Float::Left, 0.0, 0.0, 15.0, 30.0),
            (0.0, 40.0)
        );
        // Right-to-left: the cap sits at the right edge and shifts left past a right float.
        let mut f = Floats::default();
        f.push(float(Float::Right, 280.0, 20.0, 0.0, 40.0));
        assert_eq!(
            f.place_initial(Float::Right, 285.0, 0.0, 15.0, 30.0),
            (265.0, 0.0)
        );
        // A right-to-left cap overlapping a left float moves below it.
        let mut f = Floats::default();
        f.push(float(Float::Left, 280.0, 20.0, 0.0, 40.0));
        assert_eq!(
            f.place_initial(Float::Right, 285.0, 0.0, 15.0, 30.0),
            (285.0, 40.0)
        );
        // A previous initial letter is cleared downward rather than passed sideways.
        let mut f = Floats::default();
        assert!(f.add_initial(InitialExclusion {
            side: Float::Left,
            x: 0.0,
            top: 0.0,
            width: 30.0,
            bottom: 50.0,
        }));
        assert_eq!(
            f.place_initial(Float::Left, 0.0, 10.0, 20.0, 40.0),
            (0.0, 50.0)
        );
    }
}
