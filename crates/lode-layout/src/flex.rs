//! Flexbox layout (CSS Flexbox 1 §9), single- and multi-line.
//!
//! Implemented: `flex-direction` (all four values), `flex-grow`, `flex-shrink`, `flex-basis`
//! (`auto`, `content`, lengths and percentages) and the `flex` shorthand, `justify-content`,
//! `align-items` / `align-self` (`stretch`, `flex-start`, `flex-end`, `center`, `baseline`,
//! `start`, `end`), auto margins on flex items (§8.1), the automatic minimum size of flex items
//! (§4.5), `min-*` / `max-*` clamping with the freeze loop of §9.7, anonymous flex items for
//! text runs (see [`crate::box_gen`]), `flex-wrap` with multi-line containers (§9.3 collecting
//! into lines, §9.4 cross sizes per line, §9.6 `align-content` including `stretch`), `order`
//! (§5.4) and `row-gap` / `column-gap`.
//!
//! The steps follow §9.2 to §9.6 in order:
//! 1. Each item's margins, padding and border are resolved (percentages against the container's
//!    width; auto margins are tracked separately).
//! 2. Flex base size: a definite `flex-basis` (or, for `auto`, the item's `width` / `height`),
//!    else the content size: the max-content width in a row, the height of a layout of the item
//!    at its cross size in a column. With a content basis, a definite cross size and an
//!    `aspect-ratio`, the flex base size comes from the cross size instead (§9.2 step 3B,
//!    single-line containers only; see [`crate::aspect`]). The hypothetical main size clamps it
//!    by the item's `min-*` and `max-*`; `min-width: auto` is the content-based minimum (the
//!    smaller of the item's definite main size and its min-content size, clamped by `max-*`;
//!    `0` when the item's `overflow` is `hidden`, `scroll` or `auto`).
//! 3. The container's main size is its definite `width` / `height`; an auto-height column uses
//!    the sum of the items' outer hypothetical main sizes (clamped by `min-height` /
//!    `max-height`).
//! 4. Resolving flexible lengths (§9.7) with the freeze loop: at most one pass per item, since
//!    every pass freezes at least one.
//! 5. Cross sizes: a row lays each item out at its main size and reads its height (an auto
//!    height with an `aspect-ratio` is the main size over the ratio, §7 of CSS Box Sizing 4); a
//!    column sizes the item's width without a layout (definite width, stretch, or
//!    fit-content). The line's cross size is the container's definite cross size, else the
//!    largest outer cross size (with baseline-aligned items taken together), clamped by
//!    `min-height` / `max-height`.
//! 6. Main-axis alignment (auto margins, then `justify-content`; `space-around` and
//!    `space-evenly` act as `safe center` (flex-start) and `space-between` as `flex-start` when the free space is
//!    negative), then cross-axis alignment. The reverse directions place the items from the
//!    other end of the main axis; `start` / `end` stay on the same physical side.
//!
//! `visibility: collapse` on flex items (§4.4): a first round lays every item out uncollapsed
//! and notes the cross size of the line each collapsed item is in as its strut size; a second
//! round re-runs the algorithm with the collapsed items collected into lines with zero main
//! size and then ignored as if `display: none`, except that each line's cross size is at least
//! the largest strut of the collapsed items in it. Collapsed items are laid out in the first
//! round only: they leave no box in the layout tree and paint nothing, including descendants
//! with `visibility: visible` (the spec removes them from rendering entirely). Line wrapping,
//! flex distribution and spacing ignore the collapsed items, so they take no gaps either. The
//! second round is bounded by the existing flex re-layout budgets: when either is spent, the
//! container keeps its first-round layout (collapsed items keep their space, painting like
//! `hidden`), and the item measurements of a second round are charged to both budgets.
//!
//! Deviations (each is deliberate and bounded):
//! - Out-of-flow children (`position: absolute | fixed`) are not items: box generation keeps them
//!   in the container's `abs` list (anchor 0), so their static position is the start of the
//!   content box. The unclaimed out-of-flow descendants of the items are carried up with their
//!   static positions shifted along with the item.
//! - (z-index on a static flex item creates a stacking context: lode-paint `is_item_context`.)
//!   `position`).
//! - `order` sorts the items stably before layout, so the layout tree (hit testing, paint order)
//!   follows it as §5.4 asks; out-of-flow children keep their own list. A generated `::before` /
//!   `::after` that is plain text becomes an anonymous item that takes the pseudo-element's
//!   `order` only (its other flex properties do not apply to it).
//! - Lines are collected by the items' outer hypothetical main sizes plus the gaps (§9.3); an
//!   auto-height column container wraps only at its `max-height`. In a wrapping column a
//!   stretched item (auto width) is measured at its fit-content width, then re-laid out at the
//!   line's cross size (a re-layout counted against [`MAX_FLEX_RELAYOUTS`]; when the budget is
//!   spent it keeps its fit-content width). `align-content` has no effect on `nowrap`
//!   containers (their one line is the whole cross size).
//! - A percentage `gap` resolves against the content width (`column-gap`) and the definite
//!   content height (`row-gap`; an indefinite height counts 0). Gaps are capped like all
//!   lengths ([`MAX_COORD`]).
//! - In a `wrap-reverse` container `flex-start` / `flex-end` swap for `align-items`,
//!   `align-self` and `align-content`, while `start` / `end` stay on the same physical side;
//!   baseline-aligned items sit against the line's cross-end then. `align-content:
//!   space-around | space-evenly | space-between` with negative free space start-align the
//!   lines.
//! - An item's min-/max-content contribution uses [`crate::intrinsic`]'s block rules (a nested
//!   flex row adds up its items); it does not look at flex factors, so a row of shrinkable items
//!   may report a larger min-content width than a browser.
//! - A column item that needs its height decided (grow, shrink, `stretch`ed row item) is laid
//!   out a second time at the final size. Re-layouts are bounded per layout pass by
//!   [`MAX_FLEX_RELAYOUTS`] and by the work they cost ([`MAX_FLEX_RELAYOUT_WORK`]); once either
//!   is spent, the first layout is kept and only the box's content
//!   height is set to the final size (descendants with percentage heights or flex factors do not
//!   see it). The auto-height measures of flex and grid items are memoized per layout pass
//!   ([`BlockLayout::measure_auto`]), so a container that is laid out again does not lay its
//!   items out again only to measure them: nested stretched items cost each level about two
//!   layouts, not one per ancestor.
//! - `overflow: clip` does not make an item's automatic minimum size 0 (only a scroll container
//!   does). A stretched item (§9.8: its used height is definite for its descendants) is laid
//!   out again when a box in it has a percentage height or offset, so that the percentage
//!   resolves against it.
//! - An item whose content height decides nothing is not measured, but laid out once at its used
//!   size ([`height_without_content`]); and a new height of an item in which nothing reads it is
//!   only written down ([`BlockLayout::ignores_height`]).
//! - Baseline alignment: `baseline` / `first baseline` align first baselines, `last baseline`
//!   aligns last baselines, as separate baseline-sharing groups per line (CSS Box Alignment 3
//!   §9.2). A first-baseline group is anchored at the line's cross start, a last-baseline group
//!   at its cross end; `wrap-reverse` inverts both. An item without a baseline of its own uses
//!   the bottom of its border box. In a column, horizontal text falls back to self-start
//!   or self-end. For a box without a natural baseline, synthesize one from its border box
//!   (CSS Box Alignment 3 §9.1: assumed `vertical-lr` for `ltr`, `vertical-rl` for `rtl`), the
//!   border edge on the line-under side (the right edge for `ltr`, the left one for `rtl`).
//! - The first baseline of a flex container is that of its first baseline-aligned item, else of
//!   its first item; the last baseline is that of the last item aligned on `last baseline`
//!   (or else the endmost item) of the endmost line.

use lode_css::{
    AlignContent, AlignItems, ComputedStyle, FlexBasis, FlexDirection, FlexWrap, Gap,
    JustifyContent, LengthPercentageAuto, SizeKeyword, Visibility,
};

use crate::LayoutBox;
use crate::block::{
    BlockLayout, CollapsedMargin, ContainingBlock, Flow, PendingAbs, apply_relative, clamp_size,
    content_size, horizontal_edges, lp_to_lpa, resolve_lp, resolve_margin, size_limits,
    width_sizes,
};
use crate::box_gen::{BoxContent, BoxNode};
use crate::intrinsic::Intrinsic;
use crate::text_system::{MAX_COORD, TextSystem, finite, non_negative};
use crate::translate;

/// The fractions of the free space before the static position of an out-of-flow child `child`
/// of the flex container with style `container`, in the horizontal and vertical axis (CSS
/// Flexbox 1 §4.1: the child is the sole flex item, aligned by `justify-content` in the main
/// axis and `align-self` in the cross axis; 0 is the left / top edge of the content box, 1 the
/// right / bottom one).
pub(crate) fn static_fractions(container: &ComputedStyle, child: &ComputedStyle) -> (f32, f32) {
    let row = matches!(
        container.flex_direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let rtl = container.direction == lode_css::Direction::Rtl;
    // Main-start is at the far end: `row-reverse` / `column-reverse`, or a row in an `rtl`
    // container (but not both: `row-reverse` in `rtl` runs left to right).
    let main_reverse = matches!(
        container.flex_direction,
        FlexDirection::RowReverse | FlexDirection::ColumnReverse
    ) != (row && rtl);
    let wrap_reverse = container.flex_wrap == FlexWrap::WrapReverse;
    // `space-between` and the like place one item at the start. `flex-*` follow the reversal
    // of the main axis; `start` / `end` follow the container's inline axis for a row, which
    // `direction` flips, and its block axis for a column, which it does not.
    let main = match container.justify_content.with_room(0.0).logical(row, rtl) {
        JustifyContent::Center
        | JustifyContent::SafeCenter
        | JustifyContent::SpaceAround
        | JustifyContent::SpaceEvenly => 0.5,
        JustifyContent::FlexEnd | JustifyContent::SafeFlexEnd => {
            if main_reverse {
                0.0
            } else {
                1.0
            }
        }
        JustifyContent::Start => {
            if row && rtl {
                1.0
            } else {
                0.0
            }
        }
        JustifyContent::End | JustifyContent::SafeEnd => {
            if row && rtl {
                0.0
            } else {
                1.0
            }
        }
        JustifyContent::Left | JustifyContent::Right => unreachable!(),
        JustifyContent::Normal
        | JustifyContent::Stretch
        | JustifyContent::FlexStart
        | JustifyContent::SpaceBetween => {
            if main_reverse {
                1.0
            } else {
                0.0
            }
        }
    };
    // The cross axis of a row is vertical: `start` / `end` are the block start / end, and only
    // `wrap-reverse` swaps `flex-start` with `flex-end`. The cross axis of a column is
    // horizontal: cross-start is the inline-start (the right in `rtl`) and `wrap-reverse`
    // swaps it, while `start` / `end` stay on the inline side.
    // Whether the cross-start of a column is its left side (the vertical cross axis always
    // starts at the top).
    let start_left = if wrap_reverse { rtl } else { !rtl };
    let cross = match cross_align(child, container, row).with_room(0.0) {
        AlignItems::AnchorCenter | AlignItems::Center | AlignItems::SafeCenter => 0.5,
        AlignItems::FlexEnd => {
            if row {
                if wrap_reverse { 0.0 } else { 1.0 }
            } else if start_left {
                1.0
            } else {
                0.0
            }
        }
        AlignItems::End => {
            if row {
                1.0
            } else if rtl {
                0.0
            } else {
                1.0
            }
        }
        AlignItems::Start => {
            if row {
                0.0
            } else if rtl {
                1.0
            } else {
                0.0
            }
        }
        // A flex container has no placement direction of its own: `flow-start` / `flow-end`
        // act as `start` / `end`.
        AlignItems::FlowStart | AlignItems::SelfStart | AlignItems::Left => {
            if row {
                0.0
            } else if rtl {
                1.0
            } else {
                0.0
            }
        }
        AlignItems::FlowEnd
        | AlignItems::SafeEnd
        | AlignItems::SafeFlexEnd
        | AlignItems::SelfEnd
        | AlignItems::Right => {
            if row {
                1.0
            } else if rtl {
                0.0
            } else {
                1.0
            }
        }
        // `stretch` and the baseline values fall back to `flex-start`.
        AlignItems::FlexStart
        | AlignItems::Stretch
        | AlignItems::Baseline
        | AlignItems::LastBaseline => {
            if row {
                if wrap_reverse { 1.0 } else { 0.0 }
            } else if start_left {
                0.0
            } else {
                1.0
            }
        }
    };
    if row { (main, cross) } else { (cross, main) }
}

/// How many flex items may be laid out a second time in one layout pass (see the module
/// documentation).
pub(crate) const MAX_FLEX_RELAYOUTS: usize = 65_536;

/// The work (boxes laid out, plus about one unit per four glyphs of their lines) that the flex
/// item re-layouts of one layout pass may spend together. [`MAX_FLEX_RELAYOUTS`] alone does not
/// bound the time: each re-layout costs the item's whole subtree, which can hold thousands of
/// boxes, and a re-layout of an item that holds nested flex containers re-measures them all.
/// Once spent, items keep their first layout as when the count runs out.
pub(crate) const MAX_FLEX_RELAYOUT_WORK: usize = 600_000;

/// The content box of a flex container.
#[derive(Copy, Clone, Debug)]
pub(crate) struct FlexArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    /// The used content height when it is definite (already clamped by `min-` / `max-height`).
    pub height: Option<f32>,
    pub min_height: f32,
    pub max_height: Option<f32>,
}

pub(crate) struct FlexOutput<'b> {
    pub children: Vec<LayoutBox>,
    /// The used content height of the container.
    pub height: f32,
    pub first_baseline: Option<f32>,
    /// Baseline of the last item (or the last `last baseline` item) of the endmost line.
    pub last_baseline: Option<f32>,
    /// The out-of-flow descendants of the items, and the container's own out-of-flow children are
    /// added by the caller.
    pub abs: Vec<PendingAbs<'b>>,
    /// Grid containers only: the grid area edges of the container's own out-of-flow children, in
    /// the order of `BoxNode::abs` (see [`PendingAbs::set_area`]).
    pub abs_areas: Vec<[Option<f32>; 4]>,
    /// Grid containers only: the used tracks.
    pub tracks: Option<std::sync::Arc<crate::GridTracks>>,
}

#[derive(Copy, Clone)]
struct Axis {
    row: bool,
    /// Main-start is at the far end (right or bottom): `row-reverse`, `column-reverse`, or a row
    /// in an `rtl` container (but not both: `row-reverse` in `rtl` runs left to right).
    reverse: bool,
    /// The container's `direction` is `rtl`. The cross axis of a column then starts on the right.
    rtl: bool,
}

/// An item laid out with its margin box's top left corner at (0, 0) and auto margins 0.
pub(crate) struct Measured<'b> {
    pub layout: LayoutBox,
    /// First baseline relative to the margin box's top edge.
    pub baseline: Option<f32>,
    /// Last baseline relative to the margin box's top edge.
    pub last_baseline: Option<f32>,
    /// Out-of-flow descendants nobody inside the item claimed (static positions relative to the
    /// item's current place).
    pub abs: Vec<PendingAbs<'b>>,
}

/// What a container needs from the auto-height layout of an item (see
/// [`BlockLayout::measure_auto`]).
#[derive(Copy, Clone, Debug)]
pub(crate) struct ItemSize {
    /// The content height of the layout.
    pub height: f32,
    /// Its first baseline relative to the margin box's top edge.
    pub baseline: Option<f32>,
    /// Its last baseline relative to the margin box's top edge.
    pub last_baseline: Option<f32>,
    /// The bottom of its border box relative to the margin box's top edge (not made finite).
    pub border_bottom: f32,
}

/// The item's own alignment. The items of a `-webkit-box` have none.
fn own_align(item: &ComputedStyle, container: &ComputedStyle) -> Option<AlignItems> {
    item.align_self.filter(|_| !container.webkit_box)
}

/// The alignment of an item in the cross axis. That of a column is horizontal: `self-start` and
/// `self-end` follow the direction of the item there.
fn cross_align(item: &ComputedStyle, container: &ComputedStyle, row: bool) -> AlignItems {
    let rtl = |s: &ComputedStyle| s.direction == lode_css::Direction::Rtl;
    let own = own_align(item, container).unwrap_or(container.align_items);
    own.in_direction(!row && rtl(item), !row && rtl(container))
}

/// An item's box address, content width, containing block width and containing block height
/// (bit patterns): the inputs of an auto-height [`BlockLayout::measure_item`].
pub(crate) type ItemSizeKey = (usize, u32, u32, Option<u32>);

/// Logical margins (main-start, main-end, cross-start, cross-end); `None` is `auto`.
#[derive(Copy, Clone)]
struct Margins {
    ms: Option<f32>,
    me: Option<f32>,
    cs: Option<f32>,
    ce: Option<f32>,
}

struct Item<'a> {
    node: &'a BoxNode,
    margins: Margins,
    main_pb: f32,
    cross_pb: f32,
    base: f32,
    min: f32,
    max: f32,
    hyp: f32,
    target: f32,
    frozen: bool,
    align: AlignItems,
    /// The container is a `-webkit-box`: `-webkit-box-flex` holds.
    webkit: bool,
    /// A stretched item of a wrapping column: its width is the line's cross size, known only
    /// once the lines are.
    stretch_pending: bool,
    /// The second round of `visibility: collapse` (§4.4): the item is ignored from the main
    /// axis and from rendering, and only its strut contributes to its line's cross size.
    collapsed: bool,
    /// The cross size of the line the collapsed item was in during the first round (§4.4).
    strut: f32,
    /// Content-box cross size (a row learns it from the layout).
    cross: f32,
    /// Whether `cross` is definite (a column's width from a definite `width` or a single-line
    /// `stretch`): then a content `flex-basis` follows from the aspect ratio (§9.2 step 3B).
    cross_definite: bool,
    /// A column item's content height (its layout at the cross size).
    natural: Option<f32>,
    /// The item's content min-/max-content widths, once measured.
    intrinsic: Option<Intrinsic>,
    /// The content width the item was measured at (auto height) and what that layout gave.
    measured_width: f32,
    size: Option<ItemSize>,
    /// That layout, unless it was measured earlier in the pass (see
    /// [`BlockLayout::measure_auto`]).
    measured: Option<Box<Measured<'a>>>,
    /// Its content height decides nothing (see [`height_without_content`]), so it is laid out once,
    /// at its used size.
    unmeasured: bool,
}

impl Item<'_> {
    fn main_margins(&self) -> f32 {
        self.margins.ms.unwrap_or(0.0) + self.margins.me.unwrap_or(0.0)
    }
    fn cross_margins(&self) -> f32 {
        self.margins.cs.unwrap_or(0.0) + self.margins.ce.unwrap_or(0.0)
    }
    fn outer_main(&self, size: f32) -> f32 {
        finite(size + self.main_pb + self.main_margins())
    }
    fn outer_cross(&self) -> f32 {
        finite(self.cross + self.cross_pb + self.cross_margins())
    }
    fn auto_cross(&self) -> bool {
        self.margins.cs.is_none() || self.margins.ce.is_none()
    }
    fn flex_factor(&self, grow: bool) -> f32 {
        if self.webkit {
            self.node.style.webkit_flex.flex
        } else if grow {
            self.node.style.flex_grow
        } else {
            self.node.style.flex_shrink
        }
    }
}

/// The item's inner (content-box) cross size when it is definite (§9.2 step 3B): a column's
/// used width (see [`Item::cross_definite`]), or a row's `height` clamped by `min-height` /
/// `max-height` (an auto or percentage height of an indefinite container is not definite).
fn cross_size(it: &Item, axis: Axis, area: FlexArea) -> Option<f32> {
    if axis.row {
        let st = &it.node.style;
        let h = content_size(&st.height, area.height, it.cross_pb, st.box_sizing)?;
        let limits = size_limits(
            st,
            st.min_height.clone(),
            st.max_height.clone(),
            area.height,
            it.cross_pb,
        );
        Some(clamp_size(h, limits))
    } else {
        it.cross_definite.then_some(it.cross)
    }
}

pub(crate) fn vertical_edges(style: &ComputedStyle, cbw: f32) -> f32 {
    resolve_lp(&style.padding.top, cbw)
        + resolve_lp(&style.padding.bottom, cbw)
        + non_negative(style.border_width.top)
        + non_negative(style.border_width.bottom)
}

/// The physical margins (top, right, bottom, left) of logical ones.
fn physical(axis: Axis, ms: f32, me: f32, cs: f32, ce: f32) -> (f32, f32, f32, f32) {
    if axis.row {
        let (l, r) = if axis.reverse { (me, ms) } else { (ms, me) };
        (cs, r, ce, l)
    } else {
        let (t, b) = if axis.reverse { (me, ms) } else { (ms, me) };
        let (l, r) = if axis.rtl { (ce, cs) } else { (cs, ce) };
        (t, r, b, l)
    }
}

/// The justification of the main axis: (leading space, space between items) for `free` px.
/// `start` / `end` are the container's inline-start / end side (physical left / right for a
/// row, the right / left in an `rtl` one); the leading space is measured from main-start, which
/// is the far end when the axis is reversed.
fn justify(j: JustifyContent, axis: Axis, free: f32, n: usize) -> (f32, f32) {
    // A row's start side is the right one in `rtl`; a column's is always the top.
    let start_far = axis.row && axis.rtl;
    let j = j.with_room(free);
    let j = match (j.logical(axis.row, axis.rtl), axis.reverse == start_far) {
        (JustifyContent::Start, true) | (JustifyContent::End, false) => JustifyContent::FlexStart,
        (JustifyContent::End, true) | (JustifyContent::Start, false) => JustifyContent::FlexEnd,
        (j, _) => j,
    };
    let n = n as f32;
    match j {
        JustifyContent::Left | JustifyContent::Right => unreachable!(),
        JustifyContent::Normal
        | JustifyContent::Stretch
        | JustifyContent::FlexStart
        | JustifyContent::Start
        | JustifyContent::End => (0.0, 0.0),
        JustifyContent::FlexEnd | JustifyContent::SafeFlexEnd | JustifyContent::SafeEnd => {
            (free, 0.0)
        }
        JustifyContent::Center | JustifyContent::SafeCenter => (free / 2.0, 0.0),
        JustifyContent::SpaceBetween => {
            if free > 0.0 && n > 1.0 {
                (0.0, free / (n - 1.0))
            } else {
                (0.0, 0.0)
            }
        }
        JustifyContent::SpaceAround => {
            if free > 0.0 && n > 1.0 {
                (free / n / 2.0, free / n)
            } else {
                // `safe center`: a negative free space overflows on the end side only.
                (free.max(0.0) / 2.0, 0.0)
            }
        }
        JustifyContent::SpaceEvenly => {
            if free > 0.0 && n > 1.0 {
                (free / (n + 1.0), free / (n + 1.0))
            } else {
                // `safe center`: a negative free space overflows on the end side only.
                (free.max(0.0) / 2.0, 0.0)
            }
        }
    }
}

/// Where everything goes: the container's resolved geometry.
#[derive(Copy, Clone)]
struct Frame {
    axis: Axis,
    area: FlexArea,
    main_size: f32,
    line_cross: f32,
    /// The line's physical offset from the content box's cross start.
    line_pos: f32,
    /// `wrap-reverse`: cross-start and cross-end are swapped.
    flip: bool,
    /// The largest baseline offset of the baseline-aligned items (from the line's cross start),
    /// and the largest extent below the baseline.
    baseline_before: f32,
    baseline_after: f32,
    /// The same for the items aligned on `last baseline`.
    last_baseline_before: f32,
    last_baseline_after: f32,
    /// What each auto main margin gets.
    auto_share: f32,
    lead: f32,
    between: f32,
}

/// Where one item goes and how big it is.
struct Placement {
    /// Used content width and (forced) content height.
    width: f32,
    forced: Option<f32>,
    /// Top left of the margin box.
    x: f32,
    y: f32,
    /// Resolved margins.
    margin: crate::EdgeSizes,
    outer_main: f32,
    /// Which baseline the item aligns on (`None`: it takes no part in baseline alignment).
    baseline: Option<BaselineKind>,
}

/// The baseline alignment preference shared by the items of one baseline-sharing group.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum BaselineKind {
    /// `baseline` / `first baseline`.
    First,
    /// `last baseline`.
    Last,
}

/// Whether `it` takes part in baseline alignment (it has no auto cross margins) and which
/// baseline it uses.
fn baseline_kind(it: &Item, axis: Axis) -> Option<BaselineKind> {
    // A horizontal line's natural text baseline runs across a column's
    // alignment axis. It cannot share a cross-axis baseline there. Use
    // self-start/end for those items, retaining edge synthesis for boxes
    // without a natural baseline.
    if it.auto_cross() || (!axis.row && it.size.is_some_and(|s| s.baseline.is_some())) {
        return None;
    }
    match it.align {
        AlignItems::Baseline => Some(BaselineKind::First),
        AlignItems::LastBaseline => Some(BaselineKind::Last),
        _ => None,
    }
}

/// The baseline `it` aligns on, measured from the cross-start edge of its margin box.
///
/// A row item uses its first or last baseline in the container's cross axis (its block axis);
/// without one it uses the bottom of its border box. A column's cross axis is its inline axis,
/// where a horizontal-writing item has no baseline, so one is synthesized from its border box
/// (CSS Box Alignment 3 §9.1): the baseline is the border edge on the line-under side of the
/// assumed axis-compatible writing mode (`vertical-lr` for `ltr`: the right edge; `vertical-rl`
/// for `rtl`: the left edge).
fn baseline_offset(it: &Item, axis: Axis, kind: BaselineKind) -> f32 {
    if !axis.row {
        let ltr = it.node.style.direction == lode_css::Direction::Ltr;
        let cs = it.margins.cs.unwrap_or(0.0);
        return if ltr != axis.rtl {
            finite(cs + it.cross + it.cross_pb)
        } else {
            cs
        };
    }
    let Some(s) = it.size else {
        return 0.0;
    };
    let b = match kind {
        BaselineKind::First => s.baseline,
        BaselineKind::Last => s.last_baseline,
    };
    b.unwrap_or_else(|| finite(s.border_bottom))
}

/// A flex line: items `start..end` of the (ordered) item list.
#[derive(Copy, Clone)]
struct Line {
    start: usize,
    end: usize,
    /// The line's cross size.
    cross: f32,
    /// The largest strut of the collapsed items in the line (0 without collapse, §4.4).
    strut: f32,
    /// The first-baseline group's extent above and below the baseline.
    before: f32,
    after: f32,
    /// The last-baseline group's extent above and below the baseline.
    last_before: f32,
    last_after: f32,
    /// The physical offset of the line from the content box's cross start.
    pos: f32,
}

/// A computed `gap` in px; `basis` is the percentage base (`None`: indefinite, counts 0).
pub(crate) fn gap_px(g: &Gap, basis: Option<f32>) -> f32 {
    match g {
        Gap::Normal => 0.0,
        Gap::Size(lp) => non_negative(resolve_lp(lp, basis.unwrap_or(0.0))),
    }
}

/// What a line may be over the container and still fit: a container as wide as its content gets
/// that width from another sum of the same numbers, which can round to a little less.
const FIT_EPSILON: f32 = 0.01;

/// §9.3: the item ranges of the lines. A `nowrap` container has one line; a wrapping one breaks
/// before the item that no longer fits in `avail` (the first item of a line always stays).
/// In the second round of `visibility: collapse` (§4.4) collapsed items have zero main size,
/// take no gap and never start a line; they stay on the line at their place in the order.
#[inline(never)]
fn collect_lines(items: &[Item], wrap: bool, avail: f32, gap: f32) -> Vec<std::ops::Range<usize>> {
    if items.is_empty() {
        return Vec::new();
    }
    if !wrap {
        return std::iter::once(0..items.len()).collect();
    }
    let mut lines = Vec::new();
    let (mut start, mut used, mut active) = (0, 0.0f32, false);
    for (i, it) in items.iter().enumerate() {
        if it.collapsed {
            continue;
        }
        let outer = it.outer_main(it.hyp);
        if active && finite(used + gap + outer) > avail + FIT_EPSILON {
            lines.push(start..i);
            start = i;
            used = outer;
        } else if active {
            used = finite(used + gap + outer);
        } else {
            used = outer;
            active = true;
        }
    }
    lines.push(start..items.len());
    lines
}

/// The sum of the items' outer hypothetical main sizes and the gaps between them.
fn hypothetical_line_size(items: &[Item], gap: f32) -> f32 {
    let mut sum = 0.0f32;
    let mut n = 0usize;
    for i in items {
        if i.collapsed {
            continue;
        }
        sum += i.outer_main(i.hyp);
        n += 1;
    }
    finite(sum + gap * n.saturating_sub(1) as f32)
}

/// A line's content cross size and the extents of its two baseline groups above and below
/// their baselines (CSS Flexbox 1 §9.4: each baseline-sharing group is sized on its own).
#[inline(never)]
fn line_geometry(items: &[Item], axis: Axis) -> Line {
    let (mut before, mut after, mut last_before, mut last_after, mut other) =
        (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for it in items {
        if it.collapsed {
            continue;
        }
        match baseline_kind(it, axis) {
            Some(BaselineKind::First) => {
                let off = baseline_offset(it, axis, BaselineKind::First);
                before = before.max(off);
                after = after.max(it.outer_cross() - off);
            }
            Some(BaselineKind::Last) => {
                let off = baseline_offset(it, axis, BaselineKind::Last);
                last_before = last_before.max(off);
                last_after = last_after.max(it.outer_cross() - off);
            }
            None => other = other.max(it.outer_cross()),
        }
    }
    Line {
        start: 0,
        end: 0,
        cross: finite(other.max(before + after).max(last_before + last_after)),
        strut: 0.0,
        before,
        after,
        last_before,
        last_after,
        pos: 0.0,
    }
}

/// §9.4 and §9.6: the container's cross size, and the lines' cross sizes and offsets.
#[inline(never)]
fn arrange_lines(
    lines: &mut [Line],
    axis: Axis,
    area: FlexArea,
    cs: &ComputedStyle,
    gap: f32,
    clamp_height: impl Fn(f32) -> f32,
) -> f32 {
    let n = lines.len();
    let gaps = gap * n.saturating_sub(1) as f32;
    // §4.4: after the lines' cross sizes are calculated, a line is at least as tall (or wide)
    // as the largest strut of the collapsed items in it; the lines then stretch and align as
    // usual.
    for l in lines.iter_mut() {
        l.cross = l.cross.max(l.strut);
    }
    let content = finite(lines.iter().map(|l| l.cross).sum::<f32>() + gaps);
    let container = non_negative(if axis.row {
        area.height.unwrap_or_else(|| clamp_height(content))
    } else {
        area.width
    });
    if cs.flex_wrap == FlexWrap::NoWrap {
        // The one line is the container's whole cross size (`align-content` does not apply).
        if let Some(l) = lines.first_mut() {
            l.cross = container;
        }
        return container;
    }
    let flip = cs.flex_wrap == FlexWrap::WrapReverse;
    let mut free = finite(container - content);
    if cs.align_content == AlignContent::Stretch && free > 0.0 && n > 0 {
        let share = free / n as f32;
        for l in lines.iter_mut() {
            l.cross = finite(l.cross + share);
        }
        free = 0.0;
    }
    // In the order of the lines: `start` is where the first line sits.
    let (lead, between) = {
        use AlignContent::*;
        let nf = n as f32;
        match (cs.align_content, flip) {
            (Stretch | FlexStart | Baseline, _) | (Start, false) | (End, true) => (0.0, 0.0),
            (FlexEnd, _) | (End, false) | (Start, true) => (free, 0.0),
            (Center, _) => (free / 2.0, 0.0),
            (SpaceBetween, _) if free > 0.0 && n > 1 => (0.0, free / (nf - 1.0)),
            (SpaceAround, _) if free > 0.0 => (free / nf / 2.0, free / nf),
            (SpaceEvenly, _) if free > 0.0 => (free / (nf + 1.0), free / (nf + 1.0)),
            _ => (0.0, 0.0),
        }
    };
    let mut at = lead;
    for l in lines.iter_mut() {
        l.pos = finite(if flip { container - at - l.cross } else { at });
        at = finite(at + l.cross + gap + between);
    }
    container
}

/// Decides where item `it` goes (§9.5 and §9.6), given its logical main offset `offset`.
#[inline(never)]
fn plan_item(it: &mut Item, f: &Frame, offset: f32) -> Placement {
    let axis = f.axis;
    let ms = it.margins.ms.unwrap_or(f.auto_share);
    let me = it.margins.me.unwrap_or(f.auto_share);
    let outer_main = finite(it.target + it.main_pb + ms + me);

    let st = &it.node.style;
    let free_cross = finite(f.line_cross - it.outer_cross());
    let (mut cs, mut ce) = (it.margins.cs.unwrap_or(0.0), it.margins.ce.unwrap_or(0.0));
    let mut cross_offset = 0.0;
    let mut stretched = false;
    if it.auto_cross() {
        if free_cross > 0.0 {
            let autos = usize::from(it.margins.cs.is_none()) + usize::from(it.margins.ce.is_none());
            let share = free_cross / autos as f32;
            if it.margins.cs.is_none() {
                cs = share;
            }
            if it.margins.ce.is_none() {
                ce = share;
            }
        }
    } else {
        match it.align.with_room(free_cross) {
            AlignItems::Stretch if axis.row => {
                let pv = it.cross_pb;
                let h = f.area.height;
                // Only `auto` stretches (§9.4 step 11): a percentage of a height that is not known
                // gives the height of the content, but is not `auto`.
                let auto = !matches!(
                    st.height,
                    LengthPercentageAuto::Percent(_) | LengthPercentageAuto::Calc(_)
                );
                if auto
                    && content_size(&st.height, h, pv, st.box_sizing).is_none()
                    && !st.size_keywords.height.is_intrinsic()
                {
                    let limits =
                        size_limits(st, st.min_height.clone(), st.max_height.clone(), h, pv);
                    let content = it.cross;
                    let cap = if st.size_keywords.max_height.is_intrinsic() {
                        content
                    } else {
                        limits.1
                    };
                    let floor = if st.size_keywords.min_height.is_intrinsic() {
                        content
                    } else {
                        limits.0
                    };
                    it.cross = clamp_size(f.line_cross - it.cross_margins() - pv, (floor, cap));
                    stretched = true;
                }
                // An item that does not fill the line acts as `flex-start`.
                if f.flip {
                    cross_offset = finite(f.line_cross - it.outer_cross());
                }
            }
            AlignItems::Stretch => {
                // A column item's stretched width was decided with its cross size, except in a
                // wrapping column, where the line decides it.
                if it.stretch_pending {
                    let sizes = width_sizes(
                        st,
                        Some(f.area.width),
                        it.cross_pb,
                        None,
                        it.intrinsic,
                        it.cross_margins(),
                    );
                    let limits = (sizes.min.unwrap_or(0.0), sizes.max.unwrap_or(MAX_COORD));
                    it.cross = clamp_size(f.line_cross - it.cross_margins() - it.cross_pb, limits);
                }
                if f.flip {
                    cross_offset = finite(f.line_cross - it.outer_cross());
                }
            }
            AlignItems::FlexStart => {
                if f.flip {
                    cross_offset = free_cross;
                }
            }
            AlignItems::FlexEnd => {
                if !f.flip {
                    cross_offset = free_cross;
                }
            }
            AlignItems::Start | AlignItems::SelfStart | AlignItems::Left => {}
            AlignItems::End | AlignItems::SelfEnd | AlignItems::Right => cross_offset = free_cross,
            // A flex container has no placement direction of its own: `flow-start` /
            // `flow-end` act as `start` / `end`.
            AlignItems::FlowStart => {}
            AlignItems::FlowEnd => cross_offset = free_cross,
            AlignItems::AnchorCenter | AlignItems::Center | AlignItems::SafeCenter => {
                cross_offset = free_cross / 2.0
            }
            AlignItems::SafeEnd | AlignItems::SafeFlexEnd => cross_offset = free_cross,
            AlignItems::Baseline | AlignItems::LastBaseline
                if baseline_kind(it, axis).is_none() =>
            {
                let reverse = (it.node.style.direction == lode_css::Direction::Rtl) != axis.rtl;
                if (it.align == AlignItems::LastBaseline) != reverse {
                    cross_offset = free_cross;
                }
            }
            AlignItems::Baseline | AlignItems::LastBaseline => {
                let kind = if it.align == AlignItems::LastBaseline {
                    BaselineKind::Last
                } else {
                    BaselineKind::First
                };
                let off = baseline_offset(it, axis, kind);
                let (before, after) = match kind {
                    BaselineKind::First => (f.baseline_before, f.baseline_after),
                    BaselineKind::Last => (f.last_baseline_before, f.last_baseline_after),
                };
                // A first-baseline group sits against the line's cross start and a
                // last-baseline group against its cross end; `wrap-reverse` swaps the two
                // physical sides.
                cross_offset = if (kind == BaselineKind::First) != f.flip {
                    before - off
                } else {
                    finite(f.line_cross - after - off)
                };
            }
        }
    }

    let (main_origin, cross_origin) = if axis.row {
        (f.area.x, f.area.y)
    } else {
        (f.area.y, f.area.x)
    };
    let along = if axis.reverse {
        main_origin + f.main_size - offset - outer_main
    } else {
        main_origin + offset
    };
    let across = if axis.rtl && !axis.row {
        // A column's cross-start is its right edge in `rtl`: the offsets above count from there.
        let outer_cross = finite(it.cross + it.cross_pb + cs + ce);
        cross_origin + f.area.width - f.line_pos - cross_offset - outer_cross
    } else {
        cross_origin + f.line_pos + cross_offset
    };
    let (mt, mr, mb, ml) = physical(axis, ms, me, cs, ce);
    let (x, y) = if axis.row {
        (along, across)
    } else {
        (across, along)
    };
    let (width, forced) = if axis.row {
        (it.target, stretched.then_some(it.cross))
    } else {
        (it.cross, Some(it.target))
    };
    Placement {
        width,
        forced,
        x: finite(x),
        y: finite(y),
        margin: crate::EdgeSizes {
            top: mt,
            right: mr,
            bottom: mb,
            left: ml,
        },
        outer_main,
        baseline: baseline_kind(it, axis),
    }
}

/// Moves a laid-out item (margin box at the origin, auto margins 0) to its place and records
/// its resolved margins. Returns the item's first and last baselines in absolute coordinates
/// (the bottom of its border box when it has none).
#[inline(never)]
fn place_item(m: &mut Measured<'_>, p: &Placement) -> (f32, f32) {
    let old = m.layout.dimensions.margin;
    let (dx, dy) = (p.x + p.margin.left - old.left, p.y + p.margin.top - old.top);
    translate(&mut m.layout, dx, dy);
    for a in &mut m.abs {
        a.shift(dx, dy);
    }
    m.layout.dimensions.margin = p.margin;
    let bottom = {
        let bb = m.layout.dimensions.border_box();
        finite(bb.y + bb.height)
    };
    (
        m.baseline.map_or(bottom, |b| finite(b + dy)),
        m.last_baseline.map_or(bottom, |b| finite(b + dy)),
    )
}

/// An item laid out and placed by [`BlockLayout::flex_final`].
struct FinalItem<'b> {
    measured: Box<Measured<'b>>,
    baseline: f32,
    last_baseline: f32,
    /// The item aligns on the first baselines of its line.
    baseline_aligned: bool,
    /// The item aligns on the last baselines of its line.
    last_aligned: bool,
    /// Where the next item of the line starts along the main axis.
    next_offset: f32,
}

/// Moves the layout and the pending out-of-flow boxes of a placed item into the container's.
#[inline(never)]
fn collect_item<'b>(
    mut m: Box<Measured<'b>>,
    child_cb: ContainingBlock,
    children: &mut Vec<LayoutBox>,
    abs: &mut Vec<PendingAbs<'b>>,
) {
    abs.append(&mut m.abs);
    let mut layout = m.layout;
    apply_relative(&mut layout, child_cb);
    children.push(layout);
}

/// What [`BlockLayout::layout_flex`] works on between its steps.
struct FlexState<'b> {
    axis: Axis,
    wrap: bool,
    items: Vec<Item<'b>>,
    main_gap: f32,
    cross_gap: f32,
    main_size: f32,
    lines: Vec<Line>,
    cross_size: f32,
}

/// The key of the memoized item sizes: the box, the width, the containing block's width and
/// (when the item uses it) height.
type ItemKey = (usize, u32, u32, Option<u32>);

/// The key of [`BlockLayout::measure_auto`]. Out of line with the rest of the bookkeeping: the
/// frames of the measuring are on the stack once per nesting level.
#[inline(never)]
fn item_key(node: &BoxNode, width: f32, cbw: f32, cb_height: Option<f32>) -> ItemKey {
    let st = &node.style;
    let pct = |v: LengthPercentageAuto| {
        matches!(
            v,
            LengthPercentageAuto::Percent(_) | LengthPercentageAuto::Calc(_)
        )
    };
    let uses_cb_height = [&st.height, &st.min_height, &st.max_height]
        .into_iter()
        .any(|v| pct(v.clone()));
    (
        std::ptr::from_ref(node) as usize,
        width.to_bits(),
        cbw.to_bits(),
        cb_height.filter(|_| uses_cb_height).map(f32::to_bits),
    )
}

/// The measured item for a laid-out block.
#[inline(never)]
fn into_measured(r: Box<crate::block::BlockResult<'_>>) -> Box<Measured<'_>> {
    let r = *r;
    Box::new(Measured {
        layout: r.layout,
        baseline: r.first_baseline.map(finite),
        last_baseline: r.last_baseline.map(finite),
        abs: r.abs,
    })
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// Lays `node` out as a flex item at content width `width` (content height `height` when
    /// forced), with its margin box's top left corner at (0, 0).
    #[inline(never)]
    pub(crate) fn measure_item<'b>(
        &self,
        node: &'b BoxNode,
        width: f32,
        height: Option<f32>,
        cbw: f32,
        cb_height: Option<f32>,
    ) -> Box<Measured<'b>> {
        let flow = Flow::Flex {
            width,
            height,
            content: false,
        };
        self.layout_item(node, flow, cbw, cb_height)
    }

    /// Lays `node` out as the flex item `flow` in a containing block of these sizes.
    #[inline(never)]
    fn layout_item<'b>(
        &self,
        node: &'b BoxNode,
        flow: Flow,
        cbw: f32,
        cb_height: Option<f32>,
    ) -> Box<Measured<'b>> {
        let cb = ContainingBlock {
            x: 0.0,
            width: cbw,
            height: cb_height,
            rtl: false,
            justify_items: lode_css::AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        let r = self.layout_block(node, cb, 0.0, CollapsedMargin::default(), flow);
        into_measured(r)
    }

    /// The height of the content of `node` at content width `width`: its height if its own
    /// `height`, `min-height` and `max-height` were not there. Memoized like
    /// [`Self::measure_auto`].
    #[inline(never)]
    fn content_height(&self, node: &BoxNode, width: f32, cbw: f32) -> f32 {
        // No containing block has this height, and none is given: nothing here depends on it.
        let key = (
            std::ptr::from_ref(node) as usize,
            width.to_bits(),
            cbw.to_bits(),
            Some(u32::MAX),
        );
        if let Some(s) = self.item_sizes.borrow().get(&key) {
            return s.height;
        }
        let flow = Flow::Flex {
            width,
            height: None,
            content: true,
        };
        let m = self.layout_item(node, flow, cbw, None);
        self.remember_size(key, &m).height
    }

    /// Learns the content heights of the items of a column that have a `height` of their own,
    /// where they matter: as a content `flex-basis`, and as the automatic minimum of an item that
    /// may get less than its `height` (§4.5).
    #[inline(never)]
    fn flex_contents(&self, fl: &mut FlexState<'_>, area: FlexArea) {
        let room = area.height.or(area.max_height);
        let mut used = 0.0f32;
        let mut count = 0usize;
        for i in fl.items.iter().filter(|i| !i.collapsed) {
            used += i.outer_main(i.natural.unwrap_or(0.0));
            count += 1;
        }
        let gaps = fl.main_gap * count.saturating_sub(1) as f32;
        let full = room.is_some_and(|r| used + gaps > r);
        for it in &mut fl.items {
            if it.collapsed
                || it.unmeasured
                || !wants_content_height(it, area, full)
                || (matches!(it.node.style.flex_basis, FlexBasis::Auto)
                    && self.scrolls_content(it.node))
            {
                continue;
            }
            let work = self.flex_relayout_work.get();
            if work == 0 {
                return;
            }
            let before = self.block_layouts.get();
            it.natural = Some(non_negative(
                self.content_height(it.node, it.cross, area.width),
            ));
            let spent = self.block_layouts.get().saturating_sub(before);
            self.flex_relayout_work.set(work.saturating_sub(spent));
        }
    }

    /// Measures `node` laid out as an item at content width `width` with an auto height
    /// ([`Self::measure_item`] with no forced height), memoized per layout pass by the box and
    /// the sizes. Returns the layout too when it was made now; on a memo hit there is none, and
    /// the caller lays the item out when it places it (as it would after a re-layout anyway).
    ///
    /// Without it, a stretched item whose final height differs from its measured one is laid
    /// out again, and that layout measures the item's own items once more at the same sizes: a
    /// chain of nested grid or flex items with stretched heights lays out each subtree once per
    /// ancestor (quadratic in the nesting depth). With it every level is measured once and laid
    /// out once more at most.
    #[inline(never)]
    pub(crate) fn measure_auto<'b>(
        &self,
        node: &'b BoxNode,
        width: f32,
        cbw: f32,
        cb_height: Option<f32>,
    ) -> (ItemSize, Option<Box<Measured<'b>>>) {
        // With an auto height, the containing block's height reaches the layout only through a
        // percentage `height`, `min-height` or `max-height` of the item itself (its children's
        // percentages resolve against its own height), so it is left out of the key otherwise. A container laid out
        // again at a definite height then still finds its items' measures.
        let key = item_key(node, width, cbw, cb_height);
        if let Some(s) = self.item_sizes.borrow().get(&key) {
            return (*s, None);
        }
        let m = self.measure_item(node, width, None, cbw, cb_height);
        (self.remember_size(key, &m), Some(m))
    }

    /// Memoizes the size of the measured item `m` under `key`.
    #[inline(never)]
    fn remember_size(&self, key: ItemKey, m: &Measured<'_>) -> ItemSize {
        let bb = m.layout.dimensions.border_box();
        let size = ItemSize {
            height: m.layout.dimensions.content.height,
            baseline: m.baseline,
            last_baseline: m.last_baseline,
            border_bottom: bb.y + bb.height,
        };
        self.item_sizes.borrow_mut().insert(key, size);
        size
    }

    /// The item's final layout: the measured one when it already has the used size, else a
    /// new one (see [`MAX_FLEX_RELAYOUTS`] and [`MAX_FLEX_RELAYOUT_WORK`]). The decision uses
    /// the measured size, so an item whose measured layout was not kept (see
    /// [`Self::measure_auto`]) is laid out once, not first at its measured size again.
    #[inline(never)]
    fn final_item<'b>(
        &self,
        it: &mut Item<'b>,
        p: &Placement,
        definite: bool,
        area: FlexArea,
    ) -> Box<Measured<'b>> {
        let (cbw, cb_height) = (area.width, area.height);
        if it.unmeasured {
            return self.measure_item(it.node, p.width, p.forced, cbw, cb_height);
        }
        let size = match it.size {
            Some(s) => s,
            None => {
                let (s, m) = self.measure_auto(it.node, p.width, cbw, cb_height);
                it.measured_width = p.width;
                it.measured = m;
                s
            }
        };
        let width_differs = (it.measured_width - p.width).abs() > 0.01;
        // A stretched item's height is definite for its descendants (§9.8), so percentage
        // heights below it resolve even when the measured height already equals the final one.
        let height_differs = p.forced.is_some_and(|h| {
            (size.height - h).abs() > 0.01
                || (definite && height_read_below(it.node, &mut { HEIGHT_READERS }))
        });
        let only_height = !width_differs && it.measured.is_some();
        if (width_differs || height_differs) && !(only_height && self.ignores_height(it.node)) {
            let budget = self.flex_budget.get();
            let work = self.flex_relayout_work.get();
            if budget > 0 && work > 0 {
                self.flex_budget.set(budget - 1);
                let before = self.block_layouts.get();
                let m = self.measure_item(it.node, p.width, p.forced, cbw, cb_height);
                let spent = self.block_layouts.get().saturating_sub(before);
                self.flex_relayout_work
                    .set(self.flex_relayout_work.get().saturating_sub(spent));
                return m;
            }
        }
        let mut m = match it.measured.take() {
            Some(m) => m,
            None => self.measure_item(it.node, it.measured_width, None, cbw, cb_height),
        };
        if let (true, Some(h)) = (height_differs, p.forced) {
            m.layout.dimensions.content.height = non_negative(h);
        }
        m
    }

    /// Whether a given height changes nothing of the layout of the item `node` but its own
    /// height: an ordinary block container that is no containing block for positioned boxes, does
    /// not align its content, and has nothing in it that reads the height.
    #[inline(never)]
    pub(crate) fn ignores_height(&self, node: &BoxNode) -> bool {
        let st = self.style_of(node);
        !thorough()
            && matches!(
                st.display,
                lode_css::Display::Block
                    | lode_css::Display::Inline
                    | lode_css::Display::InlineBlock
            )
            && st.position == lode_css::Position::Static
            && !st.is_multicol()
            && !st.writing_mode.is_vertical()
            && st.align_content == AlignContent::Stretch
            && st.aspect_ratio.is_none()
            && !st.effective_line_clamp_auto()
            && !crate::block::contains_positioned(&st)
            && node.replaced().is_none()
            && !self.is_form_control(node)
            && !height_read_below(node, &mut { HEIGHT_READERS })
    }

    /// Lays out the flex items `boxes` of `container` in `area`.
    ///
    /// A container with a `visibility: collapse` item runs the algorithm twice (§4.4): first
    /// uncollapsed to note each collapsed item's strut, then with the collapsed items replaced
    /// by struts. Both budgets bound the second round; when either is spent the single
    /// uncollapsed round is kept (collapsed items then paint as `hidden`).
    ///
    /// Kept small on purpose: only this frame, [`Self::measure_item`] and the block layout stay
    /// on the stack while an item is laid out (the work between layouts is done by leaf
    /// functions), so deeply nested flex containers cost little stack.
    #[inline(never)]
    pub(crate) fn layout_flex<'b>(
        &self,
        container: &'b BoxNode,
        boxes: &'b [BoxNode],
        area: FlexArea,
    ) -> FlexOutput<'b> {
        let own = self.style_of(container);
        let cs = &*own;
        let has_collapsed = boxes
            .iter()
            .any(|b| b.style.visibility == Visibility::Collapse);
        if !has_collapsed || self.flex_budget.get() == 0 || self.flex_relayout_work.get() == 0 {
            return self.flex_layout_round(cs, boxes, area, false, None);
        }
        // First round: everything uncollapsed, through the line arrangement, to learn the cross
        // size of each collapsed item's line (its strut).
        let mut fl = self.flex_prepare(cs, boxes, area, false);
        if !fl.axis.row {
            self.flex_measure(&mut fl.items, false, fl.wrap, area, false);
            self.flex_contents(&mut fl, area);
        }
        self.flex_resolve(&mut fl, area);
        if fl.axis.row {
            self.flex_measure(&mut fl.items, true, fl.wrap, area, false);
        }
        self.flex_arrange(&mut fl, cs, area);
        let mut struts = vec![0.0f32; fl.items.len()];
        for line in &fl.lines {
            for (off, it) in fl.items[line.start..line.end].iter().enumerate() {
                if it.node.style.visibility == Visibility::Collapse {
                    struts[line.start + off] = line.cross;
                }
            }
        }
        self.flex_layout_round(cs, boxes, area, true, Some(&struts))
    }

    /// One round of flex layout: `collapse_round` is the second round of §4.4, where the
    /// collapsed items carry their `struts` and are ignored except for those.
    #[inline(never)]
    fn flex_layout_round<'b>(
        &self,
        cs: &ComputedStyle,
        boxes: &'b [BoxNode],
        area: FlexArea,
        collapse_round: bool,
        struts: Option<&[f32]>,
    ) -> FlexOutput<'b> {
        let cbw = area.width;
        if collapse_round {
            let budget = self.flex_budget.get();
            self.flex_budget.set(budget.saturating_sub(1));
        }
        let mut fl = self.flex_prepare(cs, boxes, area, collapse_round);
        if let Some(struts) = struts {
            for (i, it) in fl.items.iter_mut().enumerate() {
                if it.collapsed {
                    it.strut = struts.get(i).copied().unwrap_or(0.0);
                }
            }
        }
        if !fl.axis.row {
            // The content height of a column item is the layout of it at its cross size.
            self.flex_measure(&mut fl.items, false, fl.wrap, area, collapse_round);
            self.flex_contents(&mut fl, area);
        }
        self.flex_resolve(&mut fl, area);
        if fl.axis.row {
            self.flex_measure(&mut fl.items, true, fl.wrap, area, collapse_round);
        }
        self.flex_arrange(&mut fl, cs, area);

        let child_cb = ContainingBlock {
            x: area.x,
            width: cbw,
            height: area.height,
            rtl: false,
            justify_items: lode_css::AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        let mut children = Vec::with_capacity(fl.items.len());
        let mut first_baseline = None;
        let mut last_baseline = None;
        let mut abs = Vec::new();
        let mut baseline_found = false;
        let mut last_found = false;
        let last_line = fl.lines.len().saturating_sub(1);
        for line_idx in 0..fl.lines.len() {
            let (start, end) = (fl.lines[line_idx].start, fl.lines[line_idx].end);
            let first_active = (start..end).find(|&i| !fl.items[i].collapsed);
            let last_active = (start..end).rev().find(|&i| !fl.items[i].collapsed);
            let frame = Self::flex_frame(&fl, line_idx, cs, area);
            let mut offset = frame.lead;
            for idx in start..end {
                if fl.items[idx].collapsed {
                    continue;
                }
                let f = self.flex_final(&mut fl.items[idx], &frame, offset, area);
                if line_idx == 0 {
                    if f.baseline_aligned && !baseline_found {
                        first_baseline = Some(f.baseline);
                        baseline_found = true;
                    } else if Some(idx) == first_active && !baseline_found {
                        first_baseline = Some(f.baseline);
                    }
                }
                if line_idx == last_line {
                    if f.last_aligned && !last_found {
                        last_baseline = Some(f.last_baseline);
                        last_found = true;
                    } else if Some(idx) == last_active && !last_found {
                        last_baseline = Some(f.last_baseline);
                    }
                }
                offset = f.next_offset;
                collect_item(f.measured, child_cb, &mut children, &mut abs);
            }
        }

        FlexOutput {
            children,
            height: non_negative(if fl.axis.row {
                fl.cross_size
            } else {
                fl.main_size
            }),
            first_baseline,
            last_baseline,
            abs,
            abs_areas: Vec::new(),
            tracks: None,
        }
    }

    #[inline(never)]
    fn flex_frame(
        fl: &FlexState<'_>,
        line: usize,
        cs: &ComputedStyle,
        area: FlexArea,
    ) -> Box<Frame> {
        let line = &fl.lines[line];
        Box::new(main_axis_frame(
            &fl.items[line.start..line.end],
            cs,
            fl.axis,
            area,
            fl.main_size,
            line,
            fl.main_gap,
        ))
    }

    /// The final layout of one item at `offset` along the main axis of `frame`, placed.
    #[inline(never)]
    fn flex_final<'b>(
        &self,
        it: &mut Item<'b>,
        frame: &Frame,
        offset: f32,
        area: FlexArea,
    ) -> FinalItem<'b> {
        let p = plan_item(it, frame, offset);
        // In a column of an indefinite height the heights of its items are not definite either.
        let definite = frame.axis.row || area.height.is_some();
        let mut measured = self.final_item(it, &p, definite, area);
        let (baseline, last_baseline) = place_item(&mut measured, &p);
        FinalItem {
            measured,
            baseline,
            last_baseline,
            baseline_aligned: p.baseline == Some(BaselineKind::First),
            last_aligned: p.baseline == Some(BaselineKind::Last),
            next_offset: finite(offset + p.outer_main + frame.between),
        }
    }

    /// The axes, the items (margins and edges resolved, a column's cross size) and the gaps of a
    /// flex container. No layout. Out of line, with the other steps below, and boxed: the
    /// recursive [`Self::layout_flex`] stays small (it is on the stack once per nesting level).
    #[inline(never)]
    fn flex_prepare<'b>(
        &self,
        cs: &ComputedStyle,
        boxes: &'b [BoxNode],
        area: FlexArea,
        collapse_round: bool,
    ) -> Box<FlexState<'b>> {
        let row = matches!(
            cs.flex_direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let rtl = cs.direction == lode_css::Direction::Rtl;
        let axis = Axis {
            row,
            // CSS Flexbox §5.1: in an `rtl` container a row's main-start is the right edge, so
            // `row` runs right to left and `row-reverse` left to right.
            reverse: matches!(
                cs.flex_direction,
                FlexDirection::RowReverse | FlexDirection::ColumnReverse
            ) != (row && rtl),
            rtl,
        };
        let cbw = area.width;
        let wrap = cs.flex_wrap != FlexWrap::NoWrap;
        // §5.4: items are laid out, and so painted, in `order` (a stable sort).
        let mut ordered: Vec<&'b BoxNode> = boxes.iter().collect();
        ordered.sort_by_key(|b| b.style.order);
        let items: Vec<Item<'b>> = ordered
            .into_iter()
            .map(|b| self.prepare_item(b, cs, axis, area, wrap, collapse_round))
            .collect();
        let column_gap = gap_px(&cs.column_gap, Some(cbw));
        let row_gap = gap_px(&cs.row_gap, area.height);
        let (main_gap, cross_gap) = if axis.row {
            (column_gap, row_gap)
        } else {
            (row_gap, column_gap)
        };
        Box::new(FlexState {
            axis,
            wrap,
            items,
            main_gap,
            cross_gap,
            main_size: 0.0,
            lines: Vec::new(),
            cross_size: 0.0,
        })
    }

    /// Lays out every item once at its cross size (`row == false`: a column, to learn its content
    /// height) or its target main size (`row`: the cross size of the line). Collapsed items of
    /// the second round are skipped; a new layout there is charged to the flex budgets.
    #[inline(never)]
    fn flex_measure(
        &self,
        items: &mut [Item<'_>],
        row: bool,
        wrap: bool,
        area: FlexArea,
        charge: bool,
    ) {
        let cbw = area.width;
        for it in items {
            if it.collapsed {
                continue;
            }
            let before = self.block_layouts.get();
            let known = height_without_content(it, row, wrap, area, self.scrolls_content(it.node));
            it.unmeasured = known.is_some();
            if let Some(h) = known.filter(|_| !thorough()) {
                if !row {
                    it.natural = Some(h);
                }
            } else if row {
                let (size, m) = self.measure_auto(it.node, it.target, cbw, area.height);
                if charge {
                    self.charge_collapse_round(before, m.is_some());
                }
                it.cross = non_negative(size.height);
                it.measured_width = it.target;
                it.size = Some(size);
                it.measured = m;
            } else {
                let (size, m) = self.measure_auto(it.node, it.cross, cbw, area.height);
                if charge {
                    self.charge_collapse_round(before, m.is_some());
                }
                it.natural = Some(non_negative(size.height));
                it.measured_width = it.cross;
                it.size = Some(size);
                it.measured = m;
            }
        }
    }

    /// Charges an item measure of the second `visibility: collapse` round (§4.4) to the flex
    /// re-layout count and work budgets.
    #[inline(never)]
    fn charge_collapse_round(&self, before: usize, laid_out: bool) {
        if laid_out {
            let budget = self.flex_budget.get();
            self.flex_budget.set(budget.saturating_sub(1));
        }
        self.charge_relayout(before);
    }

    /// Takes what was laid out since `before`, a count of [`Self::block_layouts`], from the work
    /// that repeated layouts may spend.
    pub(crate) fn charge_relayout(&self, before: usize) {
        let spent = self.block_layouts.get().saturating_sub(before);
        let work = self.flex_relayout_work.get();
        self.flex_relayout_work.set(work.saturating_sub(spent));
    }

    /// The flex base sizes, the lines and the resolved flexible lengths. No layout.
    #[inline(never)]
    fn flex_resolve(&self, fl: &mut FlexState<'_>, area: FlexArea) {
        let (axis, cbw, wrap) = (fl.axis, area.width, fl.wrap);
        for it in &mut fl.items {
            if it.collapsed {
                it.target = 0.0;
                continue;
            }
            self.size_item(it, axis, area, wrap);
        }

        let clamp_height =
            |v: f32| clamp_size(v, (area.min_height, area.max_height.unwrap_or(MAX_COORD)));
        // The main space lines are broken at (a column of auto height wraps at `max-height`).
        let avail = if axis.row {
            cbw
        } else {
            area.height.or(area.max_height).unwrap_or(MAX_COORD)
        };
        let ranges = collect_lines(&fl.items, fl.wrap, avail, fl.main_gap);
        fl.main_size = if axis.row {
            cbw
        } else {
            area.height.unwrap_or_else(|| {
                let longest = ranges
                    .iter()
                    .map(|r| hypothetical_line_size(&fl.items[r.clone()], fl.main_gap))
                    .fold(0.0, f32::max);
                clamp_height(longest)
            })
        };
        for r in &ranges {
            let active = fl.items[r.clone()].iter().filter(|i| !i.collapsed).count();
            let gaps = fl.main_gap * active.saturating_sub(1) as f32;
            resolve_flexible_lengths(&mut fl.items[r.clone()], finite(fl.main_size - gaps));
        }
        fl.lines = ranges
            .iter()
            .map(|r| Line {
                start: r.start,
                end: r.end,
                cross: 0.0,
                strut: 0.0,
                before: 0.0,
                after: 0.0,
                last_before: 0.0,
                last_after: 0.0,
                pos: 0.0,
            })
            .collect();
    }

    /// The geometry of the lines and the cross size of the container. No layout.
    #[inline(never)]
    fn flex_arrange(&self, fl: &mut FlexState<'_>, cs: &ComputedStyle, area: FlexArea) {
        let axis = fl.axis;
        for line in &mut fl.lines {
            let strut = fl.items[line.start..line.end]
                .iter()
                .filter(|it| it.collapsed)
                .map(|it| it.strut)
                .fold(0.0f32, f32::max);
            *line = Line {
                start: line.start,
                end: line.end,
                strut,
                ..line_geometry(&fl.items[line.start..line.end], axis)
            };
        }
        let clamp_height =
            |v: f32| clamp_size(v, (area.min_height, area.max_height.unwrap_or(MAX_COORD)));
        fl.cross_size = arrange_lines(&mut fl.lines, axis, area, cs, fl.cross_gap, clamp_height);
    }

    /// Resolves the item's margins and edges and (in a column) its cross size. No layout.
    #[inline(never)]
    fn prepare_item<'a>(
        &self,
        node: &'a BoxNode,
        container: &ComputedStyle,
        axis: Axis,
        area: FlexArea,
        wrap: bool,
        collapse_round: bool,
    ) -> Item<'a> {
        let st = &node.style;
        let cbw = area.width;
        let ph = horizontal_edges(st, cbw);
        let pv = vertical_edges(st, cbw);
        let (ml, mr) = (
            resolve_margin(&st.margin.left, cbw),
            resolve_margin(&st.margin.right, cbw),
        );
        let (mt, mb) = (
            resolve_margin(&st.margin.top, cbw),
            resolve_margin(&st.margin.bottom, cbw),
        );
        let margins = if axis.row {
            let (ms, me) = if axis.reverse { (mr, ml) } else { (ml, mr) };
            Margins {
                ms,
                me,
                cs: mt,
                ce: mb,
            }
        } else {
            let (ms, me) = if axis.reverse { (mb, mt) } else { (mt, mb) };
            // Cross-start of a column is the right side in an `rtl` container.
            let (cs, ce) = if axis.rtl { (mr, ml) } else { (ml, mr) };
            Margins { ms, me, cs, ce }
        };
        let (main_pb, cross_pb) = if axis.row { (ph, pv) } else { (pv, ph) };
        let align = cross_align(st, container, axis.row);

        // Column: the cross size (width) needs no layout.
        let mut cross = 0.0;
        let mut cross_definite = false;
        let mut intrinsic = None;
        let mut stretch_pending = false;
        if !axis.row {
            let avail =
                non_negative(cbw - ph - margins.cs.unwrap_or(0.0) - margins.ce.unwrap_or(0.0));
            // An intrinsic size keyword needs the item's content measure (memoized).
            let kw_intr = st.size_keywords.any().then(|| self.content_intrinsic(node));
            intrinsic = kw_intr;
            let sizes = width_sizes(
                st,
                Some(cbw),
                ph,
                Some(avail),
                kw_intr,
                margins.cs.unwrap_or(0.0) + margins.ce.unwrap_or(0.0),
            );
            let limits = (sizes.min.unwrap_or(0.0), sizes.max.unwrap_or(MAX_COORD));
            let wants_stretch =
                align == AlignItems::Stretch && margins.cs.is_some() && margins.ce.is_some();
            // A wrapping column stretches to its line, not to the container.
            let stretch = wants_stretch && !wrap;
            stretch_pending = wants_stretch && wrap;
            let w = match sizes.width {
                Some(w) => {
                    stretch_pending = false;
                    cross_definite = true;
                    w
                }
                // A single-line column's line is as wide as the container: definite (§9.2
                // step 3B).
                None if stretch => {
                    cross_definite = true;
                    avail
                }
                None if fills_line(node) => fill_width(node, area, avail),
                None if let Some(w) = width_from_percent_height(node, area) => w,
                None => {
                    let i = self.content_intrinsic(node);
                    intrinsic = Some(i);
                    i.min.max(avail).min(i.max)
                }
            };
            cross = clamp_size(w, limits);
        }
        Item {
            node,
            margins,
            main_pb,
            cross_pb,
            base: 0.0,
            min: 0.0,
            max: MAX_COORD,
            hyp: 0.0,
            target: 0.0,
            frozen: false,
            align,
            webkit: container.webkit_box,
            stretch_pending,
            collapsed: collapse_round && st.visibility == Visibility::Collapse,
            strut: 0.0,
            cross,
            cross_definite,
            natural: None,
            intrinsic,
            measured_width: 0.0,
            size: None,
            measured: None,
            unmeasured: false,
        }
    }

    /// The item's flex base size, min and max main sizes and hypothetical main size (§9.2
    /// step 3, §4.5). No layout (a column's content height was measured already).
    #[inline(never)]
    fn size_item(&self, it: &mut Item, axis: Axis, area: FlexArea, wrap: bool) {
        let st = &it.node.style;
        let main_base = if axis.row {
            Some(area.width)
        } else {
            area.height
        };
        let (main_prop, min_prop, max_prop) = if axis.row {
            (&st.width, &st.min_width, &st.max_width)
        } else {
            (&st.height, &st.min_height, &st.max_height)
        };
        let size = |v: &LengthPercentageAuto| content_size(v, main_base, it.main_pb, st.box_sizing);
        // Width keywords (`min-content`, ...) on a row item, and column height keywords, need
        // the content measure the keyword basis stands for.
        let kw = axis.row
            && (st.size_keywords.any() || matches!(st.flex_basis, FlexBasis::Intrinsic(_)));
        let needs_content = kw
            || st.size_keywords.any_height()
            || matches!(
                st.flex_basis,
                FlexBasis::Auto | FlexBasis::Content | FlexBasis::Intrinsic(_)
            )
            || matches!(min_prop, LengthPercentageAuto::Auto);
        if needs_content && it.intrinsic.is_none() {
            it.intrinsic = Some(self.content_intrinsic(it.node));
        }
        let main_margins = it.margins.ms.unwrap_or(0.0) + it.margins.me.unwrap_or(0.0);
        if axis.row && it.natural.is_none() {
            it.natural = replaced_main_size(it, area, wrap);
        }
        let avail = non_negative(area.width - it.main_pb - main_margins);
        let scrolls = self.scrolls_content(it.node);
        let intrinsic = it.intrinsic;
        let content_max = it.natural.or(intrinsic.map(|i| i.max)).unwrap_or(0.0);
        let replaced = it.node.replaced().is_some();
        let least = |i: Intrinsic| if replaced { i.max } else { i.min };
        let content_min = it.natural.or(intrinsic.map(least)).unwrap_or(0.0);
        let content_h = non_negative(finite(it.natural.unwrap_or(0.0)));
        let col_stretch = |natural: f32| -> f32 {
            match area.height {
                Some(h) => non_negative(h - it.main_pb - main_margins),
                None => natural,
            }
        };
        // The values the keyword bases of a `calc-size()` stand for on a row flex item. `auto`
        // is the item's main size (or its content) for `width` and `flex-basis`, and the
        // automatic minimum size for `min-width`; available space only enters `fit-content`
        // and `stretch` (CSS Sizing 4 §7.1).
        let row_calc = |c: Intrinsic, auto: f32, content: f32| FlexCalcBasis {
            auto,
            content,
            min_content: c.min,
            max_content: c.max,
            fit_content: finite(c.max.min(c.min.max(avail))),
            stretch: avail,
            base: main_base,
            edges: it.main_pb,
            sizing: st.box_sizing,
        };
        let col_calc = |auto: f32, content: f32| FlexCalcBasis {
            auto,
            content,
            min_content: content,
            max_content: content,
            fit_content: content,
            stretch: col_stretch(content),
            base: main_base,
            edges: it.main_pb,
            sizing: st.box_sizing,
        };
        let main_vals = if axis.row {
            row_calc(intrinsic.unwrap_or_default(), content_max, content_max)
        } else {
            col_calc(content_h, content_h)
        };
        let main_size = if axis.row {
            match &st.size_keywords.width {
                SizeKeyword::None => size(main_prop),
                SizeKeyword::CalcSize(cs) => resolve_flex_calc_size(cs, main_vals, 0),
                k => intrinsic.and_then(|c| {
                    crate::block::keyword_width(
                        k,
                        c,
                        Some(avail),
                        main_base,
                        it.main_pb,
                        main_margins,
                        st.box_sizing,
                    )
                }),
            }
        } else {
            match &st.size_keywords.height {
                SizeKeyword::None => size(main_prop),
                k => resolve_column_keyword(k, main_vals, content_h),
            }
        };
        let max = if axis.row {
            match &st.size_keywords.max_width {
                SizeKeyword::None => size(max_prop),
                SizeKeyword::CalcSize(cs) => {
                    let c = intrinsic.unwrap_or_default();
                    let vals = row_calc(c, content_max, content_max);
                    resolve_flex_calc_size(cs, vals, 0)
                }
                k => intrinsic.and_then(|c| {
                    crate::block::keyword_width(
                        k,
                        c,
                        Some(avail),
                        main_base,
                        it.main_pb,
                        main_margins,
                        st.box_sizing,
                    )
                }),
            }
        } else {
            match &st.size_keywords.max_height {
                SizeKeyword::None => size(max_prop),
                k => resolve_column_keyword(k, main_vals, content_h),
            }
        };
        let max = non_negative(finite(max.unwrap_or(MAX_COORD)));
        // The automatic minimum size (CSS Flexbox 1 §4.5): the content-based minimum unless
        // the item scrolls its content. A `calc-size(auto, ...)` on `min-width` / `min-height`
        // uses this as its `auto` basis.
        let auto_min = non_negative(finite(if scrolls {
            0.0
        } else {
            let suggestion = main_size.map_or(content_min, |s| s.min(content_min));
            suggestion.min(max)
        }));
        let min_auto = matches!(min_prop, LengthPercentageAuto::Auto)
            && if axis.row {
                st.size_keywords.min_width == SizeKeyword::None
            } else {
                st.size_keywords.min_height == SizeKeyword::None
            };
        let min = if min_auto {
            Some(auto_min)
        } else if axis.row {
            match &st.size_keywords.min_width {
                SizeKeyword::None => {
                    crate::block::content_min_size(min_prop, main_base, it.main_pb, st.box_sizing)
                }
                SizeKeyword::CalcSize(cs) => {
                    let c = intrinsic.unwrap_or_default();
                    let vals = row_calc(c, auto_min, content_max);
                    resolve_flex_calc_size(cs, vals, 0)
                }
                k => intrinsic.and_then(|c| {
                    crate::block::keyword_width(
                        k,
                        c,
                        Some(avail),
                        main_base,
                        it.main_pb,
                        main_margins,
                        st.box_sizing,
                    )
                }),
            }
        } else {
            match &st.size_keywords.min_height {
                SizeKeyword::None => size(min_prop),
                k => resolve_column_keyword(k, col_calc(auto_min, content_h), content_h),
            }
        };
        let basis = match &st.flex_basis {
            FlexBasis::Content => None,
            FlexBasis::Intrinsic(k) if axis.row => {
                let c = intrinsic.unwrap_or_default();
                let vals = row_calc(c, main_size.unwrap_or(content_max), content_max);
                match k {
                    SizeKeyword::CalcSize(cs) => resolve_flex_calc_size(cs, vals, 0),
                    _ => crate::block::keyword_width(
                        k,
                        c,
                        Some(avail),
                        main_base,
                        it.main_pb,
                        main_margins,
                        st.box_sizing,
                    ),
                }
            }
            // Block-axis min/max content coincide at the measured cross width.
            FlexBasis::Intrinsic(k) => resolve_column_keyword(
                k,
                col_calc(main_size.unwrap_or(content_h), content_h),
                content_h,
            ),
            // An item of a `-webkit-box` is no wider than the box where its words allow it.
            _ if it.webkit && axis.row => main_size.or_else(|| {
                let c = *it
                    .intrinsic
                    .get_or_insert_with(|| self.content_intrinsic(it.node));
                Some(non_negative(avail).max(c.min).min(c.max))
            }),
            FlexBasis::Auto => main_size,
            FlexBasis::Size(lp) => size(&lp_to_lpa(lp)),
        };
        // §9.2 step 3B: a content basis (`content`, or `auto` with an auto main size) with a
        // definite cross size and an aspect ratio takes the flex base size from the cross size.
        // An explicit cross size is definite even before line collection. In a wrapping
        // column the item measurement has already excluded stretch from definite widths.
        let ratio_base = match (basis, st.aspect_ratio) {
            (None, Some(r)) => cross_size(it, axis, area).map(|cross| {
                if axis.row {
                    crate::aspect::width_from_height(
                        r,
                        cross,
                        it.main_pb,
                        it.cross_pb,
                        crate::aspect::ratio_box(st),
                    )
                } else {
                    crate::aspect::height_from_width(
                        r,
                        cross,
                        it.cross_pb,
                        it.main_pb,
                        crate::aspect::ratio_box(st),
                    )
                }
            }),
            _ => None,
        };
        let base = non_negative(finite(basis.or(ratio_base).unwrap_or(content_max)));
        let min = non_negative(finite(min.unwrap_or(0.0)));
        it.base = base;
        it.min = min;
        it.max = max;
        it.hyp = clamp_size(base, (min, max));
        it.target = it.hyp;
    }
}

/// The sizes the keyword bases of a `calc-size()` stand for while sizing a flex item.
#[derive(Clone, Copy)]
struct FlexCalcBasis {
    auto: f32,
    content: f32,
    min_content: f32,
    max_content: f32,
    fit_content: f32,
    stretch: f32,
    base: Option<f32>,
    edges: f32,
    sizing: lode_css::BoxSizing,
}

/// Resolves a `calc-size()` on a flex item's main-axis size (CSS Sizing 4 §7.1): the basis is
/// taken from `vals`, then the calculation resolves with `size` standing for it and
/// percentages against the flex container's main size (0 when indefinite).
fn resolve_flex_calc_size(
    cs: &lode_css::CalcSize,
    vals: FlexCalcBasis,
    depth: usize,
) -> Option<f32> {
    if depth > 8 {
        return None;
    }
    let basis = match &cs.basis {
        lode_css::CalcSizeBasis::Auto => vals.auto,
        lode_css::CalcSizeBasis::Content => vals.content,
        lode_css::CalcSizeBasis::MinContent => vals.min_content,
        lode_css::CalcSizeBasis::MaxContent => vals.max_content,
        lode_css::CalcSizeBasis::FitContent => vals.fit_content,
        lode_css::CalcSizeBasis::Stretch => vals.stretch,
        lode_css::CalcSizeBasis::Any => 0.0,
        lode_css::CalcSizeBasis::Length(lp) => {
            content_size(&lp_to_lpa(lp), vals.base, vals.edges, vals.sizing)?
        }
        lode_css::CalcSizeBasis::CalcSize(inner) => resolve_flex_calc_size(inner, vals, depth + 1)?,
    };
    let v = cs.resolve(Some(vals.base.unwrap_or(0.0)), basis)?;
    Some(non_negative(finite(v)))
}

/// A block-axis sizing keyword of a column flex item; the content-based keywords all resolve
/// to the content's block size `content`.
fn resolve_column_keyword(k: &SizeKeyword, vals: FlexCalcBasis, content: f32) -> Option<f32> {
    match k {
        SizeKeyword::None => None,
        SizeKeyword::CalcSize(cs) => resolve_flex_calc_size(cs, vals, 0),
        SizeKeyword::MinContent
        | SizeKeyword::MaxContent
        | SizeKeyword::FitContent
        | SizeKeyword::FitContentLp(_) => Some(content),
        SizeKeyword::Stretch => Some(vals.stretch),
        SizeKeyword::StretchLp(lp) => {
            content_size(&lp_to_lpa(lp), vals.base, vals.edges, vals.sizing)
                .map(|v| non_negative(finite(v - vals.stretch - vals.edges)))
        }
    }
}

/// Whether the height of the content of a column's item matters beside its own `height` (see
/// [`BlockLayout::flex_contents`]); `full`: the items are higher than the container.
#[inline(never)]
fn wants_content_height(it: &Item, area: FlexArea, full: bool) -> bool {
    let st = &it.node.style;
    // An image is as high as its `height` says, and a table no lower.
    if it.node.replaced().is_some()
        || st.display.is_table()
        || content_size(&st.height, area.height, it.main_pb, st.box_sizing).is_none()
    {
        return false;
    }
    match st.flex_basis {
        FlexBasis::Auto => {
            full && it.flex_factor(false) > 0.0
                && matches!(st.min_height, LengthPercentageAuto::Auto)
        }
        _ => true,
    }
}

#[cfg(test)]
thread_local! {
    /// Set by the test that compares the layouts with and without those saved.
    pub(crate) static THOROUGH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether every item is measured and laid out again, also where [`height_without_content`] and
/// [`BlockLayout::ignores_height`] save that.
#[cfg(test)]
fn thorough() -> bool {
    THOROUGH.with(std::cell::Cell::get)
}

#[cfg(not(test))]
const fn thorough() -> bool {
    false
}

/// The height to take an item for before the container's flexible sizes are known, when the height
/// of its content decides nothing: when a row's one line is as high as the container and the item
/// stretches to it (0), and in a column of a definite height for an item with a definite basis
/// (that one, within its limits) and no content-based minimum. Those are the two halves of the usual application
/// layout, a bar and a pane that takes the rest.
fn height_without_content(
    it: &Item<'_>,
    row: bool,
    wrap: bool,
    area: FlexArea,
    scrolls: bool,
) -> Option<f32> {
    let st = &it.node.style;
    area.height?;
    if wrap
        || it.webkit
        || it.node.replaced().is_some()
        || st.display.is_table()
        || st.writing_mode.is_vertical()
        || st.size_keywords.any()
        || st.size_keywords.any_height()
        || matches!(it.align, AlignItems::Baseline | AlignItems::LastBaseline)
    {
        return None;
    }
    let edges = if row { it.cross_pb } else { it.main_pb };
    let definite = |v: &LengthPercentageAuto| content_size(v, area.height, edges, st.box_sizing);
    if row {
        let stretches = it.align == AlignItems::Stretch && !it.auto_cross();
        return (stretches && definite(&st.height).is_none()).then_some(0.0);
    }
    if matches!(st.min_height, LengthPercentageAuto::Auto) && !scrolls {
        return None;
    }
    let basis = match &st.flex_basis {
        FlexBasis::Size(lp) => definite(&lp_to_lpa(lp)),
        FlexBasis::Auto => definite(&st.height),
        _ => None,
    }?;
    // It takes no less room than this from the others (see [`BlockLayout::flex_contents`]).
    let limits = (
        definite(&st.min_height).unwrap_or(0.0),
        definite(&st.max_height).unwrap_or(MAX_COORD),
    );
    Some(non_negative(clamp_size(basis, limits)))
}

/// Whether the layout of a box, or of what is in it, depends on the height of the containing
/// block when that is definite.
fn reads_height(st: &ComputedStyle) -> bool {
    let part = |v: &LengthPercentageAuto| {
        matches!(
            v,
            LengthPercentageAuto::Percent(_) | LengthPercentageAuto::Calc(_)
        )
    };
    part(&st.height)
        || part(&st.min_height)
        || part(&st.max_height)
        || part(&st.inset.top)
        || part(&st.inset.bottom)
        || st.size_keywords.any_height()
        || st.writing_mode.is_vertical()
}

/// The most boxes [`height_read_below`] looks at. More than that count as reading the height.
pub(crate) const HEIGHT_READERS: usize = 4096;

/// Whether something in `node` reads its height when that is definite. A block in it has a height
/// of its own (definite by itself, or not at all), so only the first level counts, and what
/// anonymous boxes put in between.
pub(crate) fn height_read_below(node: &BoxNode, budget: &mut usize) -> bool {
    let look = |b: &BoxNode, budget: &mut usize| {
        if *budget == 0 {
            return true;
        }
        *budget -= 1;
        reads_height(&b.style)
            || b.inline_relative.is_some()
            || (b.node.is_none() && height_read_below(b, budget))
    };
    // A float in the lines is kept with the out-of-flow boxes, which have no part in this.
    let mut floats = node.abs.iter().filter(|a| crate::block::is_float(&a.node));
    if floats.any(|a| look(&a.node, budget)) {
        return true;
    }
    match &node.content {
        BoxContent::Blocks(children) => children.iter().any(|c| look(c, budget)),
        BoxContent::Inline(items) => items.iter().any(|item| match item {
            crate::box_gen::InlineItem::Atomic(a) => look(&a.node, budget),
            crate::box_gen::InlineItem::Open(o) => {
                *budget = budget.saturating_sub(1);
                *budget == 0 || reads_height(&o.style)
            }
            _ => false,
        }),
    }
}

/// Whether the item is an `<svg>` with a ratio, but no size, of its own.
fn fills_line(node: &BoxNode) -> bool {
    let st = &node.style;
    matches!(st.width, LengthPercentageAuto::Auto)
        && matches!(st.height, LengthPercentageAuto::Auto)
        && node
            .replaced()
            .and_then(|r| r.natural(st))
            .is_some_and(|n| n.fills)
}

/// The width of an item that [`fills_line`] where there is room for `avail`: `min-height` and
/// `max-height` limit it through the ratio.
fn fill_width(node: &BoxNode, area: FlexArea, avail: f32) -> f32 {
    let st = &node.style;
    let natural = node.replaced().and_then(|r| r.natural(st));
    match crate::replaced::ratio_of(st, natural) {
        Some(ratio) => {
            let (lo, hi) = height_limits(st, area);
            clamp_size(avail, (finite(lo * ratio), finite(hi * ratio)))
        }
        None => avail,
    }
}

/// `min-height` and `max-height` of an item, for its content box.
fn height_limits(st: &ComputedStyle, area: FlexArea) -> (f32, f32) {
    size_limits(
        st,
        st.min_height.clone(),
        st.max_height.clone(),
        area.height,
        vertical_edges(st, area.width),
    )
}

/// The content width of a row's replaced item without a width of its own, where its height or
/// the room decides it (§9.2 step 3B).
#[inline(never)]
fn replaced_main_size(it: &Item, area: FlexArea, wrap: bool) -> Option<f32> {
    let st = &it.node.style;
    let replaced = it.node.replaced()?;
    let auto = |v: &LengthPercentageAuto| matches!(v, LengthPercentageAuto::Auto);
    if !auto(&st.width) {
        return None;
    }
    if !auto(&st.height) {
        return width_from_percent_height(it.node, area);
    }
    let stretches = !wrap
        && it.align == AlignItems::Stretch
        && !it.auto_cross()
        && !st.size_keywords.any()
        && !st.size_keywords.any_height();
    if stretches
        && let Some(room) = area.height
        && let Some(ratio) = crate::replaced::ratio_of(st, replaced.natural(st))
    {
        let height = room - it.cross_pb - it.cross_margins();
        let height = clamp_size(height, height_limits(st, area));
        return Some(non_negative(finite(height * ratio)));
    }
    fills_line(it.node).then(|| {
        let around = it.main_pb + it.margins.ms.unwrap_or(0.0) + it.margins.me.unwrap_or(0.0);
        fill_width(it.node, area, non_negative(area.width - around))
    })
}

/// The width a replaced item without one gets from its percentage height and its ratio, when the
/// container's height is definite: the content measure has no height to resolve it against.
fn width_from_percent_height(node: &BoxNode, area: FlexArea) -> Option<f32> {
    let r = node.replaced()?;
    let st = &node.style;
    let percent = !matches!(
        st.height,
        LengthPercentageAuto::Auto | LengthPercentageAuto::Px(_)
    );
    if !percent || st.size_keywords.any() || !matches!(st.width, LengthPercentageAuto::Auto) {
        return None;
    }
    area.height?;
    Some(crate::replaced::used_size(st, r.natural(st), Some(area.width), area.height).0)
}

/// The main-axis free space and its distribution (§9.5) for the items of one line.
#[inline(never)]
fn main_axis_frame(
    items: &[Item],
    cs: &ComputedStyle,
    axis: Axis,
    area: FlexArea,
    main_size: f32,
    line: &Line,
    gap: f32,
) -> Frame {
    let mut auto_main = 0usize;
    let mut used = 0.0f32;
    let mut n = 0usize;
    for i in items {
        if i.collapsed {
            continue;
        }
        n += 1;
        auto_main += usize::from(i.margins.ms.is_none()) + usize::from(i.margins.me.is_none());
        used += i.outer_main(i.target);
    }
    if n == 0 {
        return Frame {
            axis,
            area,
            main_size,
            line_cross: line.cross,
            line_pos: line.pos,
            flip: cs.flex_wrap == FlexWrap::WrapReverse,
            baseline_before: line.before,
            baseline_after: line.after,
            last_baseline_before: line.last_before,
            last_baseline_after: line.last_after,
            auto_share: 0.0,
            lead: 0.0,
            between: 0.0,
        };
    }
    let free = finite(main_size - used - gap * n.saturating_sub(1) as f32);
    let (lead, between, auto_share) = if auto_main > 0 && free > 0.0 {
        (0.0, 0.0, free / auto_main as f32)
    } else {
        let (lead, between) = justify(cs.justify_content, axis, free, n);
        (lead, between, 0.0)
    };
    Frame {
        axis,
        area,
        main_size,
        line_cross: line.cross,
        line_pos: line.pos,
        flip: cs.flex_wrap == FlexWrap::WrapReverse,
        baseline_before: line.before,
        baseline_after: line.after,
        last_baseline_before: line.last_before,
        last_baseline_after: line.last_after,
        auto_share,
        lead: finite(lead),
        between: finite(between + gap),
    }
}

/// §9.7: sizes the items' main sizes (`target`) to fill `main_size`. Collapsed items of the
/// second round are frozen and ignored.
fn resolve_flexible_lengths(items: &mut [Item], main_size: f32) {
    if !items.iter().any(|i| !i.collapsed) {
        return;
    }
    let hyp_sum: f32 = items
        .iter()
        .filter(|i| !i.collapsed)
        .map(|i| i.outer_main(i.hyp))
        .sum();
    let grow = hyp_sum < main_size;
    for it in items.iter_mut() {
        if it.collapsed {
            it.frozen = true;
            it.target = 0.0;
            continue;
        }
        let factor = it.flex_factor(grow);
        it.frozen = factor <= 0.0 || (grow && it.base > it.hyp) || (!grow && it.base < it.hyp);
        it.target = if it.frozen { it.hyp } else { it.base };
    }
    let sum_outer = |items: &[Item]| -> f32 {
        items
            .iter()
            .filter(|i| !i.collapsed)
            .map(|i| i.outer_main(if i.frozen { i.target } else { i.base }))
            .sum()
    };
    let initial_free = finite(main_size - sum_outer(items));
    // Every pass freezes at least one item, so this ends after at most `items.len()` passes.
    for _ in 0..=items.len() {
        if items.iter().all(|i| i.frozen) {
            break;
        }
        let mut free = finite(main_size - sum_outer(items));
        let factor_sum: f32 = items
            .iter()
            .filter(|i| !i.frozen)
            .map(|i| i.flex_factor(grow))
            .sum();
        if factor_sum < 1.0 {
            let scaled = initial_free * factor_sum;
            if scaled.abs() < free.abs() {
                free = scaled;
            }
        }
        let scaled_sum: f32 = items
            .iter()
            .filter(|i| !i.frozen)
            .map(|i| i.flex_factor(false) * i.base)
            .sum();
        for it in items.iter_mut().filter(|i| !i.frozen) {
            it.target = if free == 0.0 {
                it.base
            } else if grow {
                it.base + free * it.flex_factor(true) / factor_sum
            } else if scaled_sum > 0.0 {
                it.base + free * (it.flex_factor(false) * it.base) / scaled_sum
            } else {
                it.base
            };
            it.target = finite(it.target);
        }
        // Fix min / max violations.
        let mut total = 0.0f32;
        let mut violations = vec![0.0f32; items.len()];
        for (it, v) in items.iter_mut().zip(violations.iter_mut()) {
            if it.frozen || it.collapsed {
                continue;
            }
            let clamped = clamp_size(it.target, (it.min, it.max));
            *v = clamped - it.target;
            total += *v;
            it.target = clamped;
        }
        let mut froze_any = false;
        for (it, v) in items.iter_mut().zip(&violations) {
            if it.frozen || it.collapsed {
                continue;
            }
            let freeze = if total == 0.0 {
                true
            } else if total > 0.0 {
                *v > 0.0
            } else {
                *v < 0.0
            };
            if freeze {
                it.frozen = true;
                froze_any = true;
            }
        }
        if !froze_any {
            for it in items.iter_mut() {
                it.frozen = true;
            }
        }
    }
}
