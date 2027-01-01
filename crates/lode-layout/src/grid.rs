//! Grid layout (CSS Grid 1, parts 1 and 2): `display: grid | inline-grid`.
//!
//! Implemented: `grid-template-columns` / `grid-template-rows` (lengths, percentages, `fr`,
//! `auto`, `min-content`, `max-content`, `minmax()`, `repeat(<integer>, ...)`,
//! `repeat(auto-fill | auto-fit, ...)` (fixed sizes, and content-sized tracks whose count
//! comes from the items' content, CSS Grid 3 §3.1.1), line names in `[...]`),
//! `grid-template-areas`, `grid-template-rows: subgrid` / `grid-template-columns: subgrid`
//! (CSS Grid 2 §9: the subgrid's tracks of that axis are the parent's tracks across its span,
//! at the parent's gap; the parent's line names within the span are visible, and the subgrid's
//! own margin, border and padding are taken off its edge tracks so its inner lines stay on the
//! parent's), `grid-auto-columns` / `grid-auto-rows` (cycled over the implicit
//! tracks), `grid-auto-flow: row | column`, each sparse or `dense`, item placement by line
//! number (positive and negative), by name (`name`, `name N`, `span name`, the implicit
//! `<area>-start` / `<area>-end` lines and `grid-area: <area>`), `span <n>` and `auto`
//! (`grid-column`, `grid-row`, `grid-area` and the longhands), `row-gap` / `column-gap`,
//! `justify-content` / `align-content`, `justify-items` / `align-items` / `justify-self` /
//! `align-self`, auto margins on items, `order`, anonymous grid items for text, out-of-flow
//! children, and the §11 track sizing algorithm.
//!
//! The steps, as in the spec:
//! 0. The explicit grid ([`axis_template`]): an `auto-fill` / `auto-fit` repeat is expanded to
//!    the number of repetitions that fit the definite size (§7.2.3.2); a content-sized track of
//!    the repeat counts for its hypothetical size from the items' content (CSS Grid 3 §3.1.1,
//!    [`hypothetical_repeat`]: the columns of every grid and the lanes of a `grid-lanes`
//!    container; a grid container's rows and a subgrid item's own repeat count once). The
//!    explicit grid has as many tracks as the template or the areas, and every named line
//!    (template names, the `<area>-start` / `<area>-end` lines of areas) is collected per axis
//!    ([`AxisLines`]).
//! 1. §8.5 placement ([`place_items`]): items are taken in order-modified document order; items
//!    with both axes definite are placed first, then items with a definite row (a per-row cursor
//!    keeps them in order), then the implicit columns are counted, and the remaining items are
//!    auto-placed with the sparse row-major cursor. The implicit grid grows as needed, also in
//!    front of the explicit grid (negative lines). `grid-auto-flow: column` runs the same
//!    algorithm with the two axes swapped; `dense` restarts the search at the first slot for
//!    every item. After placement the empty tracks of an `auto-fit` repeat are removed together
//!    with their gutters ([`collapse_tracks`]).
//! 2. §11 sizing of the columns, then each item is laid out at its used width, then the rows
//!    ([`size_tracks`]): tracks are initialized (§11.4); intrinsic sizes are resolved (§11.5)
//!    with items spanning one track first, then spanning items by growing span and the items
//!    crossing flexible tracks last; free space maximizes the tracks (§11.6), flexible tracks
//!    expand with the find-the-size-of-an-fr loop (§11.7), and `auto` tracks stretch (§11.8).
//! 3. `justify-content` / `align-content` distribute the free space of the container (Box
//!    Alignment 3 §5) between the tracks, on top of the gaps ([`distributed_offsets`]); `normal`
//!    and `stretch` stretch the `auto` tracks instead (§11.8). §6 alignment inside the grid
//!    area, then the item gets its final layout.
//!
//! `direction: rtl` (horizontal writing mode only): everything is laid out in logical order from
//! the inline-start edge, then each item's area is mirrored within the content box when it is
//! placed ([`BlockLayout::grid_place_pass`]). Column line 1 is the rightmost line, so explicit
//! placement, `grid-template-areas`, `grid-auto-flow` and the track list run right to left;
//! `justify-content` / `justify-items` / `justify-self` `start` / `end` and an item's start
//! margin mirror with it. Cost: one subtraction per item.
//!
//! Column lanes (`display: grid-lanes`, CSS Grid 3 §4, [`BlockLayout::layout_lanes`]): the lanes
//! are the columns of the explicit grid, sized by the code above with the items placed as grid
//! items would be (cycling through the lanes in order; a documented deviation, as an auto item's
//! lane is only known once the lanes are sized). An item then goes to the lane run with the
//! lowest running position ([`lanes_place`]; a run never extends past the last lane). Every run
//! within `fit-tolerance` of that position ties (`normal` is 1em of the container's font, a
//! percentage of the grid-axis content width, `infinite` ties every run; see
//! [`lanes_tolerance`]), and the item takes the first tied run at or after the auto-placement
//! cursor, else the first. It stacks below it at its own height. `grid-auto-flow: dense`
//! backtracks into a space the layout skipped ([`lanes_dense`]: the first path of track
//! openings the item fits into, within the tie threshold of the lowest one and before the
//! item's normal position, over tracks of the same total used size). `fill-reverse` stacks from the block
//! end (with `align-content` `normal` the block sits at the end of a definite height),
//! `align-content` moves the block as a whole, `track-reverse` runs the lanes from the inline
//! end. `justify-items` / `justify-self` align an item in its lane, and
//! `align-items` / `align-self` in the stacking axis: the alignment container of an item is
//! its margin box plus the [`Opening`] below it, so an item whose lane leaves room below it
//! (the space a spanning item skipped, or the end of the lane) moves through that space, and
//! `stretch` grows the item over it. A row subgrid's own row is the lanes' stacking row it
//! takes, and only its items in that row size it ([`BlockLayout::lanes_subgrid_row`], §11.5
//! through the subgrid): its whole content overflows instead of growing the row, as in a
//! grid parent. In both axes `flow-start` / `flow-end` are the start and
//! end of the placement direction — [`flow_relative`] in the lanes, the fill direction in the
//! stacking axis — and outside a `grid-lanes` container they act as `start` / `end` (a flex
//! container has no placement direction of its own).
//!
//! Row lanes (`grid-lanes-direction: row`, [`BlockLayout::layout_row_lanes`]): the lanes are
//! the rows of the explicit grid, sized by the §11 code above from the items measured at
//! their shrink-to-fit inline size. An item goes into the lane run with the lowest running
//! position ([`lanes_place`], the same tie threshold) and stacks after the items of that run
//! in the inline axis at its own inline size. `grid-auto-flow: dense` backtracks into a
//! skipped space ([`lanes_dense`]), `track-reverse` runs the rows from the block end,
//! `align-content` distributes them, and `fill-reverse` stacks the items from the inline end.
//! `justify-items` / `justify-self` move an item through the [`Opening`] after it (the
//! smallest over its lanes), and `align-items` / `align-self` align it in its rows, where
//! `stretch` grows an auto height over them and `baseline` shares the first baseline of its
//! start lane ([`row_lanes_baselines`]), which shifts the item down by the largest baseline
//! offset of the lane. Last baselines share a group measured from the lane end.
//! Its own first baseline in the block axis, which is its grid axis, is
//! the grid container's (§11.6 through the subgrids, [`row_lanes_first_baseline`]). The
//! intrinsic inline size is the widest lane run. A row subgrid
//! (`grid-template-rows: subgrid`, on a `grid-lanes` or a `grid` item) takes the parent's
//! rows as its lanes, at the parent's gap, with the merged line names, and its items
//! contribute to the parent's rows per track (§11.5 through the subgrid); it is laid out
//! again once those rows are sized ([`BlockLayout::lanes_subgrid_context`]), and its auto
//! inline size is stretched over its lane run like a grid item's (`stretch`).
//!
//! Deviations (each deliberate and bounded):
//! - `justify-content` / `align-content`: `left` / `right` and the `safe` / `unsafe` keywords
//!   are invalid at parse time. `flex-start` / `flex-end` act as `start` / `end`. `center` and
//!   `end` overflow on the start side ("unsafe"); `space-between` with one track and every
//!   `space-*` value without positive free space behave as `start`.
//! - Baseline alignment: `align-items` / `align-self: baseline` (`first baseline`) forms one
//!   first-baseline sharing group per start row, and `last baseline` forms one last-baseline
//!   group per start row (CSS Box Alignment 3 §9.2: different preferences are separate groups).
//!   Items spanning rows join the group of their start row; items with an auto block margin are
//!   not members. A first-baseline member is shifted down by (largest first-baseline offset in
//!   the group minus its own) and sits against the row's block start; a last-baseline member
//!   sits against the row's block end: the group's largest distance between a member's last
//!   baseline and the bottom of its margin box is found, and each member is placed so that
//!   distance holds. An item without a baseline uses the bottom of its border box. The shift
//!   is added to the item's row contributions (all four), so the row grows by it, but the
//!   group's extra space is not modelled as a separate §11.5 pass. The grid container's first
//!   baseline is that of its first item in row-major order, its last baseline that of its last
//!   item; a row lanes container generates both from its items as well: first- and
//!   last-baseline sharing groups per start lane, and the container's first / last baseline
//!   from the items intersecting its first / last non-empty lane.
//!   `justify-items` / `justify-self` synthesize inline baselines at the border end for horizontal
//!   grid items. `flex-start` / `flex-end` act as `start` / `end`. Overflowing items are
//!   aligned "unsafe" (they may overflow on the start side).
//! - A grid item's `height: min-content` / `max-content` / `fit-content(...)` keeps its
//!   measured content block size (the max-content one) instead of being stretched over its
//!   area (Box Sizing 3 §3.2); the row is still stretched, so the item is aligned in it.
//! - Stacking-axis self-alignment: auto block margins do not take the free space (such an
//!   item stays packed). `baseline` acts as the start of the fill direction (baseline
//!   alignment is not supported in the stacking axis), and in row lanes `stretch` does too
//!   (its item is not laid out again at its opening's width). A column lanes container's
//!   last item reaches the furthest last item of any lane *in the fill direction*, so
//!   `fill-reverse` mirrors it rather than the "lowest bottom edge" of the draft (which
//!   predates a reversed fill); in row lanes the last item reaches the container's inline
//!   content size, like the end of the lane. A column subgrid item of a row lanes container
//!   keeps its measured block size (the lanes have no parent columns to take), and a row
//!   subgrid's inline size in the intrinsic sizing is the largest of its items' (its lanes
//!   are the parent's rows, which the intrinsic sizing does not have).
//! - `fit-content()` is invalid at parse time, so it never reaches layout. In row lanes
//!   (the grid axis is the block axis, [`BlockLayout::layout_row_lanes`]) an item's auto
//!   width is its shrink-to-fit width (never stretched in the stacking axis), a run ties
//!   within `fit-tolerance` of the lowest position (a percentage is of the block-axis
//!   content height), `dense` packs an item into a skipped space, items stack at the inline
//!   start (`fill-reverse` mirrors them from the inline end), `align-items` / `align-self`
//!   align an item in the lanes and `justify-items` / `justify-self` in the stacking axis
//!   (see [`Opening`]), and the intrinsic inline size is the widest lane run. In row lanes an
//!   item's percentage height stays auto (the item is laid out at its measured height, not at
//!   its area's), `justify-content` in the stacking axis acts as `start`, and `stretch` in
//!   the stacking axis acts as its start. First- and last-baseline sharing in row lanes
//!   groups the items of a start lane (a spanning item joins the group of the smallest lane
//!   it spans; an item without a baseline uses the bottom of its border box, and an item with
//!   an auto block margin leaves the group): a first-baseline member only ever shifts down
//!   to the largest baseline of the group, and a last-baseline member is placed against the
//!   lane's block end by the group's largest distance from a member's last baseline to the
//!   bottom of its margin box. The group's shift grows the lane's contributions, but the
//!   group's extra space is not modelled as a separate §11.5 pass. The
//!   tracks of an auto repeat (and every other
//!   track of the same list) must be fixed sizes, as in the grammar. In the intrinsic sizing of
//!   an `inline-grid` and without a definite container size an auto repeat counts once.
//! - Subgrid (CSS Grid 2 §9) fixes the tracks of the subgridded axis to the parent's used
//!   tracks across the span. A subgrid's own items contribute to the parent's tracks per
//!   track on both axes (§11.5 through the subgrid, nested subgrids included), and the
//!   subgrid's own start / end edges raise the first / last track they sit on. The rows need
//!   the items at their used widths, so a row subgrid's own columns are sized when its items
//!   contribute to the parent's rows. Implicit tracks in the subgridded axis are sized by the
//!   subgrid's own `grid-auto-*`. A row subgrid of a column lanes container takes the
//!   lanes' stacking row as its tracks, sized from its own items in that row
//!   ([`BlockLayout::lanes_subgrid_row`]); a row subgrid of a row lanes container takes
//!   the parent's rows in the same way. A subgrid whose parent is not a grid container is
//!   laid out as a plain grid with auto tracks (a row subgrid of a row lanes container in
//!   one implicit lane). `grid-template-areas` on a subgrid adds line names to its own
//!   lines (its areas
//!   add no tracks, so a name past its tracks is dropped). Items of a row subgrid take no
//!   part in its start rows' first-baseline sharing group.
//! - `span <name>` with no definite opposite side counts plain tracks (`span <n>`). A name that
//!   no line has resolves to the first implicit line after the explicit grid (§8.3). The tracks
//!   that `grid-template-areas` adds beyond the template are sized by `grid-auto-*`.
//! - Spanning items distribute their extra space as §11.5.1 does (equally up to growth limits,
//!   then beyond), but §11.5's "limited min-content contribution" is not used.
//! - The minimum contribution of an item follows §11.5 and §6.6: when its preferred size in
//!   the axis is definite it is the min-content contribution; otherwise the used minimum size
//!   as preferred size. With `min-*: auto` that is the content-based minimum size (the
//!   min-content size, clamped by a definite maximum size and, when it spans only tracks with
//!   a fixed maximum, by the stretch fit into their summed maxima and gutters; border, padding
//!   and margin are added afterwards), only for items that span a track with an `auto` minimum
//!   and no flexible track, and 0 content when `overflow` is not `visible`; explicit `min-*`
//!   values are used as they are. An orthogonal vertical item (a vertical writing mode in a
//!   horizontal grid) takes its row-axis content sizes from the intrinsic sizes of its
//!   transposed copy, which are its inline-axis sizes; vertical grid containers themselves are
//!   still laid out in the horizontal axes (see [`crate::vertical`]).
//! - An item's auto block size with an `aspect-ratio` is its used inline size over the ratio
//!   (CSS Box Sizing 4 §7), so a row's contribution to an auto row and the item's own height
//!   follow the ratio (clamped by `min-height` / `max-height`); see [`crate::aspect`].
//! - Percentage tracks of an indefinite size behave as `auto` while the tracks are sized; once
//!   the container's size is known (clamped by `min-height` / `max-height`) the tracks are sized
//!   again against it, so a percentage row resolves against the used height. In intrinsic sizing
//!   (`inline-grid`, grid items of a flex row) they stay `auto`.
//! - An item's percentage padding and margins resolve against its grid area's width (its
//!   contributions to the column sizing use the container's width, as the area is not known
//!   yet). Percentage heights of an item resolve against its area's height, but the track sizing
//!   measured the item with an `auto` height first; a percentage-height item is laid out a second
//!   time (counted like the re-layouts of stretched items).
//! - `inline-grid` is as wide as its columns' max-content (shrink-to-fit with min-content
//!   floor), measured by the same sizing code with a min-content / max-content constraint.
//! - Out-of-flow children (`position: absolute | fixed`) are not items. Their static position
//!   rectangle is the content box, aligned by `justify-self` / `align-self` (Box Alignment 3
//!   §6.4; `normal`, `stretch` and `baseline` act as `start`, and there is no horizontal
//!   alignment in an `rtl` grid). A `grid-lanes` container puts them at the start of its
//!   placement direction (CSS Grid 3 §abspos): with `track-reverse` that is the end of its
//!   lanes axis (the block end in row lanes, the inline end in column lanes, which an `rtl`
//!   container keeps the left edge of), so that axis of the static position is mirrored.
//!   When the grid container is their containing block (it is
//!   positioned) it is the grid area their lines name (§9.2: `auto`, lines outside the grid,
//!   and grids with an `auto-fit` collapse use the padding edge; a line between tracks is in the
//!   middle of the gutter); the writing mode is horizontal.
//! - A percentage `row-gap` of a grid with an auto height counts 0 while the rows are sized and
//!   then resolves against the content height (§11.1); a percentage column gap resolves against
//!   the content width.
//! - A stretched item (auto size, `stretch`) whose final height differs from its measured one is
//!   laid out again; those re-layouts share the budget of [`crate::flex::MAX_FLEX_RELAYOUTS`] per
//!   layout pass, after which only the box's content height is set.
//! - The first baseline of a grid container is that of its first item in row-major order and
//!   its last baseline that of its last item. A row lanes container takes its first baseline
//!   from the items intersecting its first non-empty lane and its last baseline from the items
//!   intersecting its last non-empty lane, as a grid does in that (block) axis, its subgrid
//!   items included; a column lanes container's block axis is its stacking axis, where a
//!   baseline set is not generated, so it has none (the block layer then uses its bottom
//!   edge).
//!
//! Per layout pass, [`MAX_GRID_TRACK_BUDGET`] tracks may be created by all grids together
//! (afterwards [`FALLBACK_TRACKS`] per axis) and the measuring layouts of grid items nested in
//! another grid's measuring (their auto-height measurements and the stretch re-layouts) may
//! spend [`MAX_GRID_MEASURE_WORK`] units of layout work together, a box counting 1 and text
//! like the flex re-layouts (afterwards a nested measurement uses the cached item size or zero
//! height, and a nested stretch re-layout keeps the measured layout and only sets the height);
//! a grid outside any other grid's measuring is never charged or cut short. This bounds the work of nested grids whose subtrees would otherwise be laid out
//! again at every level. The stretch re-layouts also stay within [`MAX_GRID_RELAYOUT_WORK`] and
//! the flex re-layout budget.
//!
//! Caps (docs/SECURITY_MODEL.md): [`MAX_GRID_TRACKS`] tracks per axis (explicit and implicit;
//! items past the last row or column are put into it and overlap), at most 1000 explicit tracks
//! per axis from the parser, line numbers clamped to ±10000 there, spans to 1000, at most
//! [`MAX_LEAD_TRACKS`] implicit tracks before the explicit grid, and [`MAX_GRID_WORK`] units of
//! work for occupancy checks and spanning-item distribution per container and layout (what is
//! left over is ignored: overlap checks pass and further spanning items add nothing). Dense
//! placement restarts its search for every item, so it is bounded by the same work budget. An
//! auto repeat gives at most `MAX_GRID_TEMPLATE_TRACKS` (1000) tracks in all (at least one
//! repetition), a template keeps at most 1000 line names (`MAX_GRID_LINE_NAMES`), the
//! expansion of the names of a repeat at most [`MAX_EXPANDED_LINE_NAMES`], and
//! `grid-template-areas` at most 1000 rows, columns and names each (`MAX_GRID_AREAS`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use lode_css::{
    AlignContent, AlignItems, CalcSize, CalcSizeBasis, ComputedStyle, Display, FitTolerance, Gap,
    GridAutoFlow, GridLine, GridPlacement, GridTemplateAreas, JustifyContent, LengthPercentage,
    LengthPercentageAuto, MAX_GRID_SPAN, MAX_GRID_TEMPLATE_TRACKS, TemplateExtra, TrackBreadth,
    TrackSize,
};

use crate::LayoutBox;
use crate::block::{
    BlockLayout, ContainingBlock, apply_relative, block_limits, clamp_size, content_size,
    horizontal_edges, resolve_lp, resolve_margin, size_limits, stretch_block_size, width_sizes,
};
use crate::box_gen::{AbsChild, BoxContent, BoxNode};
use crate::flex::{FlexArea, FlexOutput, ItemSize, Measured, gap_px, vertical_edges};
use crate::intrinsic::Intrinsic;
use crate::text_system::{MAX_COORD, TextSystem, finite, non_negative};
use crate::translate;

/// Most tracks per axis, explicit and implicit together. Items that would go past the last
/// row or column are put into it instead.
pub(crate) const MAX_GRID_TRACKS: usize = 10_000;
/// Most implicit tracks in front of the explicit grid (`grid-column: -5000 / 3`).
pub(crate) const MAX_LEAD_TRACKS: usize = 1000;
/// Work units (interval inserts and checks, track visits of spanning items) one container may
/// spend per layout; the rest of the work is skipped.
pub(crate) const MAX_GRID_WORK: usize = 4_000_000;
/// Tracks (both axes, every grid container, every layout of it) one layout pass may create
/// before grids fall back to [`FALLBACK_TRACKS`] per axis. Bounds hostile nesting of wide grids
/// whose subtrees are laid out again and again.
pub(crate) const MAX_GRID_TRACK_BUDGET: usize = 2_000_000;
/// Layout work (boxes laid out plus text, over the whole subtree) that the re-layouts of
/// stretched grid items may spend per layout pass, besides the flex budget of re-layouts.
/// The count alone does not bound the time: each re-layout lays out a whole subtree.
pub(crate) const MAX_GRID_RELAYOUT_WORK: usize = 600_000;
/// Layout work (boxes laid out plus text) of nested grid item measuring layouts (auto-height
/// measurements and re-layouts of stretched items run while another grid is measuring one of
/// its items) per layout pass. Once it is spent, further nested measuring uses the cached item
/// size (see [`BlockLayout::measure_auto`]) or zero height, and further nested stretched items
/// keep their measured layout with the new height set. A grid that is not inside another
/// grid's measuring is never charged or cut short, so a large flat grid keeps its layout.
/// Bounds hostile nesting of grids whose subtrees are measured again at every level.
pub(crate) const MAX_GRID_MEASURE_WORK: usize = 60_000;
/// Tracks per axis of a grid once the pass's track budget is spent (items beyond overlap).
pub(crate) const FALLBACK_TRACKS: usize = 32;
/// Items of nested subgrids that one grid layout looks at while it sizes its columns, all
/// levels together (the rest contribute nothing). Each one is placed and measured, so the
/// budget bounds hostile nesting of wide subgrids.
pub(crate) const MAX_SUBGRID_ITEMS: usize = 512;
/// Subgrids nested below one level of subgridded columns whose items still contribute to the
/// parent's track sizing; deeper ones contribute nothing (they are only laid out).
pub(crate) const MAX_SUBGRID_DEPTH: usize = 16;

// --------------------------------------------------------------------------------------- subgrid

/// One axis of the parent grid across a subgrid item's span, passed down while the item is laid
/// out (CSS Grid 2 §9). `sizes` are the parent's used track sizes with the item's own start and
/// end margin, border and padding taken off the first and last track (§9.2); `gap` is the
/// parent's gap and `names` the parent's line names within the span, in the subgrid's own line
/// numbering.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SubgridAxis {
    pub sizes: Vec<f32>,
    pub gap: f32,
    pub names: Vec<(usize, Arc<str>)>,
}

/// The subgridded axes of the grid container being laid out, bound to its box.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SubgridContext {
    pub node: usize,
    pub columns: Option<SubgridAxis>,
    pub rows: Option<SubgridAxis>,
}

/// What the items of a grid need to build their subgrid contexts: the parent's line names, its
/// leading implicit tracks and the gaps.
#[derive(Copy, Clone)]
struct SubgridEnv<'a> {
    col_lines: &'a AxisLines,
    row_lines: &'a AxisLines,
    /// Leading implicit tracks of the columns and rows.
    lead: (usize, usize),
    gaps: (f32, f32),
    rtl: bool,
}

/// The parent's tracks `start..start + span` of one axis as a subgrid item sees them (an empty
/// span is an empty track list).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn subgrid_axis(
    sizes: &[f32],
    start: usize,
    span: usize,
    gap: f32,
    lines: &AxisLines,
    lead: usize,
    (start_edge, end_edge): (f32, f32),
    flip: bool,
) -> SubgridAxis {
    let start = start.min(sizes.len());
    let span = span.min(sizes.len() - start);
    let mut sizes = sizes[start..start + span].to_vec();
    if flip {
        sizes.reverse();
    }
    // §9.2: the subgrid's own margin, border and padding are subtracted from the space allotted
    // to its tracks, which keeps its inner lines on the parent's lines.
    if let Some(first) = sizes.first_mut() {
        *first = non_negative(*first - start_edge);
    }
    if let Some(last) = sizes.last_mut() {
        *last = non_negative(*last - end_edge);
    }
    // The parent's explicit lines within the span, as the subgrid's lines `0..=span`.
    let names = subgrid_names(span, start, lead, lines, flip);
    SubgridAxis { sizes, gap, names }
}

/// The parent's line names within the tracks `start..start + span`, renumbered to the
/// subgrid's own lines `0..=span` (reversed when the parent's and the subgrid's inline
/// directions differ).
fn subgrid_names(
    span: usize,
    start: usize,
    lead: usize,
    lines: &AxisLines,
    flip: bool,
) -> Vec<(usize, Arc<str>)> {
    let first_line = start as i64 - lead as i64;
    let mut names = Vec::new();
    'outer: for (name, at) in &lines.names {
        for &line in at {
            if line < first_line || line > first_line + span as i64 {
                continue;
            }
            if names.len() >= lode_css::MAX_GRID_LINE_NAMES {
                break 'outer;
            }
            let line = (line - first_line) as usize;
            names.push((if flip { span - line } else { line }, name.clone()));
        }
    }
    names
}

/// The explicit tracks of a subgrid axis: the parent's tracks as fixed sizes, with the
/// subgrid's own line names on top of the parent's. `areas` is the subgrid's own
/// `grid-template-areas` (`true` for the columns): its areas add line names to the subgrid's
/// lines, never tracks (CSS Grid 2 §9).
#[inline(never)]
fn subgrid_template(
    axis: &SubgridAxis,
    extra: Option<&TemplateExtra>,
    areas: Option<(&GridTemplateAreas, bool)>,
) -> AxisTemplate<'static> {
    let n = axis.sizes.len();
    let tracks = axis
        .sizes
        .iter()
        .map(|&s| {
            let s = non_negative(s);
            TrackSize {
                min: TrackBreadth::Length(LengthPercentage::Px(s)),
                max: TrackBreadth::Length(LengthPercentage::Px(s)),
            }
        })
        .collect();
    let mut lines = AxisLines::new(n);
    for (line, name) in &axis.names {
        if *line <= n {
            lines.add(name.clone(), *line);
        }
    }
    if let Some(extra) = extra {
        // Blocks before a name repeat name the first lines; blocks after it name the last
        // ones. The list is truncated to the subgrid's used tracks (CSS Grid 2 §9).
        let blocks = |after: bool| {
            extra
                .names
                .iter()
                .filter(|(_, _, a)| *a == after)
                .map(|(line, _, _)| line + 1)
                .max()
                .unwrap_or(0)
        };
        let prefix = blocks(false);
        let tail = blocks(true);
        let total = n + 1;
        let mut added = 0usize;
        for (line, name, after) in &extra.names {
            let at = if *after {
                match total.checked_sub(tail) {
                    Some(base) => base + line,
                    None => total,
                }
            } else {
                *line
            };
            if at < total && added < MAX_EXPANDED_LINE_NAMES {
                lines.add(name.clone(), at);
                added += 1;
            }
        }
        // The name repeat fills the lines between the blocks written before and after it,
        // cycling its pattern and stopping at the last line (§7.2.3.2).
        let start = prefix.min(total);
        let end = total.saturating_sub(tail);
        let pattern = &extra.auto_names;
        if !pattern.is_empty() {
            'fill: for line in start..end {
                for name in &pattern[(line - start) % pattern.len()] {
                    if added >= MAX_EXPANDED_LINE_NAMES {
                        break 'fill;
                    }
                    lines.add(name.clone(), line);
                    added += 1;
                }
            }
        }
    }
    if let Some((a, columns)) = areas {
        // The subgrid's own areas name its own lines (`<area>-start` / `<area>-end`), in
        // its own line numbering; an area past its tracks names no line here.
        let mut added = 0usize;
        for area in &a.areas {
            if added + 2 > MAX_EXPANDED_LINE_NAMES {
                break;
            }
            let (s, e) = if columns {
                (area.col_start, area.col_end)
            } else {
                (area.row_start, area.row_end)
            };
            if s <= n {
                lines.add(Arc::from(format!("{}-start", area.name)), s);
                added += 1;
            }
            if e <= n {
                lines.add(Arc::from(format!("{}-end", area.name)), e);
                added += 1;
            }
        }
    }
    AxisTemplate {
        tracks: Cow::Owned(tracks),
        lines,
        fit: None,
        repeats: 0,
    }
}

/// The content edges of a subgrid item on one axis: the margin plus border and padding on the
/// physical start and end sides of `rtl` (or left / right for ltr), and whether the parent's
/// track order must be reversed for the item (the item's and parent's `direction` differ).
#[allow(clippy::too_many_arguments)]
fn subgrid_edges(it: &GItem<'_>, columns: bool, rtl: bool, parent_rtl: bool) -> ((f32, f32), bool) {
    if columns {
        let (left, right) = (
            it.margins[3].unwrap_or(0.0) + it.ph_l,
            it.margins[1].unwrap_or(0.0) + it.ph_r,
        );
        if rtl {
            ((right, left), rtl != parent_rtl)
        } else {
            ((left, right), rtl != parent_rtl)
        }
    } else {
        let (top, bottom) = (
            it.margins[0].unwrap_or(0.0) + it.pv_t,
            it.margins[2].unwrap_or(0.0) + it.pv_b,
        );
        ((top, bottom), false)
    }
}

/// Whether `node` takes the parent's columns (`grid-template-columns: subgrid`, CSS Grid 2
/// §7.2.5).
fn is_column_subgrid(node: &BoxNode) -> bool {
    matches!(node.style.display, Display::Grid | Display::InlineGrid)
        && node
            .style
            .grid_columns_extra
            .as_deref()
            .is_some_and(|e| e.subgrid)
}

/// Whether `node` takes the parent's rows (`grid-template-rows: subgrid`, CSS Grid 2 §7.2.5,
/// also on a `grid-lanes` container, whose lanes are then the parent's rows).
fn is_row_subgrid(node: &BoxNode) -> bool {
    matches!(
        node.style.display,
        Display::Grid | Display::InlineGrid | Display::GridLanes | Display::InlineGridLanes
    ) && node
        .style
        .grid_rows_extra
        .as_deref()
        .is_some_and(|e| e.subgrid)
}

/// `c` with the subgrid's own edge `e` added to every size (the edge sits on the track the
/// item starts on).
fn shift_contrib(c: Contrib, e: f32) -> Contrib {
    Contrib {
        min_content: finite(c.min_content + e),
        max_content: finite(c.max_content + e),
        auto_content: c.auto_content,
        edges: finite(c.edges + e),
        minimum_other: finite(c.minimum_other + e),
        auto_min: c.auto_min,
        preferred_definite: c.preferred_definite,
    }
}

/// The contribution of a subgrid's own edge `e` on one track.
fn edge_contrib(e: f32) -> Contrib {
    Contrib {
        min_content: e,
        max_content: e,
        auto_content: 0.0,
        edges: e,
        minimum_other: e,
        auto_min: false,
        preferred_definite: false,
    }
}

// ------------------------------------------------------------------------------------ placement

/// A grid area in tracks of the implicit grid (0-based).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Area {
    pub col: usize,
    pub cols: usize,
    pub row: usize,
    pub rows: usize,
}

/// One axis of an item's placement: boundary indices count from the start of the explicit grid
/// (line 1 is boundary 0, so lines before it are negative).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Axis {
    Definite { start: i64, span: usize },
    Auto { span: usize },
}

/// The explicit lines of one axis: how many tracks the explicit grid has and the lines that
/// have names (template line names and the `<area>-start` / `<area>-end` lines of areas).
#[derive(Default, Debug)]
pub(crate) struct AxisLines {
    /// Tracks of the explicit grid.
    pub count: usize,
    /// Name to its lines, as boundaries (line 1 is boundary 0), ascending.
    names: HashMap<Arc<str>, Vec<i64>>,
}

impl AxisLines {
    pub(crate) fn new(count: usize) -> Self {
        AxisLines {
            count,
            names: HashMap::new(),
        }
    }

    fn add(&mut self, name: Arc<str>, line: usize) {
        let v = self.names.entry(name).or_default();
        let line = line as i64;
        if let Err(at) = v.binary_search(&line) {
            v.insert(at, line);
        }
    }

    fn lines(&self, name: &str) -> &[i64] {
        self.names.get(name).map_or(&[], |v| v.as_slice())
    }

    /// §8.3: the `n`th line named `name`; past the explicit grid every implicit line has the
    /// name.
    fn nth(&self, name: &str, n: i32) -> i64 {
        let v = self.lines(name);
        let len = v.len() as i64;
        let n = i64::from(n);
        if n > 0 {
            if n <= len {
                v[(n - 1) as usize]
            } else {
                self.count as i64 + (n - len)
            }
        } else {
            let m = -n;
            if m <= len {
                v[(len - m) as usize]
            } else {
                -(m - len)
            }
        }
    }

    /// The boundary `n` lines named `name` after `from` (`dir > 0`) or before it.
    fn span_to(&self, name: &str, n: u32, from: i64, forward: bool) -> i64 {
        let v = self.lines(name);
        let n = i64::from(n);
        if forward {
            let after: Vec<i64> = v.iter().copied().filter(|&l| l > from).collect();
            match after.get((n - 1) as usize) {
                Some(&l) => l,
                None => from.max(self.count as i64) + (n - after.len() as i64),
            }
        } else {
            let before: Vec<i64> = v.iter().copied().filter(|&l| l < from).collect();
            let k = before.len() as i64;
            if n <= k {
                before[(k - n) as usize]
            } else {
                from.min(0) - (n - k)
            }
        }
    }
}

/// One side of a placement resolved against the explicit grid.
enum Edge {
    Auto,
    /// A boundary (line 1 is boundary 0; lines before it are negative).
    At(i64),
    Span(usize),
    SpanNamed(Arc<str>, u32),
}

/// §8.3: resolves one side of `grid-column` / `grid-row`.
fn resolve_edge(l: &GridLine, start: bool, lines: &AxisLines) -> Edge {
    let explicit = lines.count;
    let boundary = |line: i32| -> i64 {
        if line > 0 {
            i64::from(line) - 1
        } else {
            explicit as i64 + 1 + i64::from(line)
        }
    };
    match l {
        GridLine::Auto => Edge::Auto,
        GridLine::Line(n) => Edge::At(boundary(*n)),
        GridLine::Span(n) => Edge::Span(*n as usize),
        GridLine::Ident(name) => {
            // The edge of a named area first, else the first line with that name.
            let key = format!("{name}-{}", if start { "start" } else { "end" });
            match lines.lines(&key).first() {
                Some(&b) => Edge::At(b),
                None => Edge::At(lines.nth(name, 1)),
            }
        }
        GridLine::Named { name, n } => Edge::At(lines.nth(name, *n)),
        GridLine::SpanNamed { name, n } => Edge::SpanNamed(name.clone(), *n),
    }
}

/// CSS Grid 1 §9.2: the lines (boundaries, line 1 is 0) that bound an out-of-flow child along one
/// axis; `None` is the padding edge (`auto`). Two equal lines drop the end line; a span counts
/// from the other line and is `auto` without one.
fn abs_lines(p: &GridPlacement, lines: &AxisLines) -> (Option<i64>, Option<i64>) {
    let (s, e) = (
        resolve_edge(&p.start, true, lines),
        resolve_edge(&p.end, false, lines),
    );
    let span_cap = i64::from(MAX_GRID_SPAN);
    let (a, b) = match (s, e) {
        (Edge::At(a), Edge::At(b)) => (Some(a.min(b)), Some(a.max(b))),
        (Edge::At(a), Edge::Auto) => (Some(a), None),
        (Edge::Auto, Edge::At(b)) => (None, Some(b)),
        (Edge::At(a), Edge::Span(n)) => (Some(a), Some(a + (n as i64).min(span_cap))),
        (Edge::Span(n), Edge::At(b)) => (Some(b - (n as i64).min(span_cap)), Some(b)),
        (Edge::At(a), Edge::SpanNamed(name, n)) => (
            Some(a),
            Some(lines.span_to(&name, n, a, true).min(a + span_cap)),
        ),
        (Edge::SpanNamed(name, n), Edge::At(b)) => (
            Some(lines.span_to(&name, n, b, false).max(b - span_cap)),
            Some(b),
        ),
        _ => (None, None),
    };
    (a, b.filter(|&b| Some(b) != a))
}

/// §8.3 / §8.1: the definite or automatic placement of one axis of `p`, for the explicit grid
/// `lines`.
fn resolve_axis(p: &GridPlacement, lines: &AxisLines) -> Axis {
    let (mut s, mut e) = (
        resolve_edge(&p.start, true, lines),
        resolve_edge(&p.end, false, lines),
    );
    // A span to a named line needs the other side; without one it counts plain lines.
    let span_cap = MAX_GRID_SPAN as usize;
    if let Edge::SpanNamed(name, n) = &s {
        s = match &e {
            Edge::At(b) => {
                Edge::Span(((b - lines.span_to(name, *n, *b, false)) as usize).min(span_cap))
            }
            _ => Edge::Span(*n as usize),
        };
    }
    if let Edge::SpanNamed(name, n) = &e {
        e = match &s {
            Edge::At(b) => {
                Edge::Span(((lines.span_to(name, *n, *b, true) - b) as usize).min(span_cap))
            }
            _ => Edge::Span(*n as usize),
        };
    }
    match (s, e) {
        (Edge::At(a), Edge::At(b)) => {
            let (s, e) = (a.min(b), a.max(b));
            Axis::Definite {
                start: s,
                span: ((e - s).max(1) as usize).min(span_cap),
            }
        }
        (Edge::At(a), Edge::Span(n)) => Axis::Definite {
            start: a,
            span: n.max(1),
        },
        (Edge::At(a), _) => Axis::Definite { start: a, span: 1 },
        (Edge::Span(n), Edge::At(b)) => Axis::Definite {
            start: b - n as i64,
            span: n.max(1),
        },
        (Edge::Auto, Edge::At(b)) => Axis::Definite {
            start: b - 1,
            span: 1,
        },
        // Two spans: the end one is dropped.
        (Edge::Span(n), _) | (Edge::Auto, Edge::Span(n)) => Axis::Auto { span: n.max(1) },
        _ => Axis::Auto { span: 1 },
    }
}

/// The occupied cells of the grid: per row a sorted list of disjoint column intervals.
#[derive(Default)]
struct Occupancy {
    rows: Vec<Vec<(u32, u32)>>,
    work: usize,
}

impl Occupancy {
    fn mark(&mut self, row: usize, rows: usize, col: usize, cols: usize) {
        for r in row..row + rows {
            self.work += 1;
            if self.work > MAX_GRID_WORK {
                return;
            }
            if self.rows.len() <= r {
                self.rows.resize_with(r + 1, Vec::new);
            }
            let v = &mut self.rows[r];
            let (s, e) = (col as u32, (col + cols) as u32);
            let i = v.partition_point(|&(_, ve)| ve < s);
            let (mut ns, mut ne, mut j) = (s, e, i);
            while j < v.len() && v[j].0 <= ne {
                ns = ns.min(v[j].0);
                ne = ne.max(v[j].1);
                j += 1;
            }
            v.splice(i..j, [(ns, ne)]);
        }
    }

    /// The first column past an occupied interval that overlaps the area, if one does.
    fn conflict(&mut self, row: usize, rows: usize, col: usize, cols: usize) -> Option<usize> {
        self.work += rows;
        if self.work > MAX_GRID_WORK {
            return None;
        }
        let end = col + cols;
        let mut next: Option<usize> = None;
        for r in row..row + rows {
            let Some(v) = self.rows.get(r) else { continue };
            let i = v.partition_point(|&(_, ve)| ve as usize <= col);
            if let Some(&(s, e)) = v.get(i)
                && (s as usize) < end
            {
                next = Some(next.map_or(e as usize, |n| n.max(e as usize)));
            }
        }
        next
    }
}

/// The grid being filled by [`place_items`].
struct Grid {
    occ: Occupancy,
    areas: Vec<Area>,
    col_count: usize,
    row_count: usize,
}

impl Grid {
    fn place(&mut self, i: usize, a: Area) {
        self.areas[i] = a;
        self.occ.mark(a.row, a.rows, a.col, a.cols);
        self.col_count = self.col_count.max(a.col + a.cols);
        self.row_count = self.row_count.max(a.row + a.rows);
    }
}

/// The result of placement.
#[derive(Debug)]
pub(crate) struct Placement {
    pub areas: Vec<Area>,
    pub columns: usize,
    pub rows: usize,
    /// Implicit tracks in front of the explicit grid.
    pub lead_columns: usize,
    pub lead_rows: usize,
}

/// An axis in tracks of the implicit grid.
#[derive(Copy, Clone)]
enum Resolved {
    Def(usize, usize),
    Auto(usize),
}

/// §8.5: places the items (in order-modified document order) into the implicit grid with
/// `grid-auto-flow: row` and no names (tests).
#[inline(never)]
#[cfg(test)]
pub(crate) fn place_items(
    styles: &[&ComputedStyle],
    explicit_cols: usize,
    explicit_rows: usize,
) -> Placement {
    place_items_capped(
        styles,
        &AxisLines::new(explicit_cols),
        &AxisLines::new(explicit_rows),
        GridAutoFlow::Row,
        MAX_GRID_TRACKS,
    )
}

/// [`place_items`] with the explicit lines of both axes, the flow and at most `cap` tracks per
/// axis.
#[inline(never)]
pub(crate) fn place_items_capped(
    styles: &[&ComputedStyle],
    col_lines: &AxisLines,
    row_lines: &AxisLines,
    flow: GridAutoFlow,
    cap: usize,
) -> Placement {
    let (explicit_cols, explicit_rows) = (col_lines.count, row_lines.count);
    let n = styles.len();
    let cols: Vec<Axis> = styles
        .iter()
        .map(|s| resolve_axis(&s.grid_column, col_lines))
        .collect();
    let rows: Vec<Axis> = styles
        .iter()
        .map(|s| resolve_axis(&s.grid_row, row_lines))
        .collect();
    let lead = |axes: &[Axis]| -> usize {
        let min = axes
            .iter()
            .filter_map(|a| match a {
                Axis::Definite { start, .. } => Some(*start),
                Axis::Auto { .. } => None,
            })
            .min()
            .unwrap_or(0)
            .min(0);
        (-min).min(MAX_LEAD_TRACKS.min(cap / 2) as i64) as usize
    };
    let (lead_c, lead_r) = (lead(&cols), lead(&rows));
    let absolute = |a: Axis, lead: usize| -> Resolved {
        match a {
            Axis::Definite { start, span } => {
                let s = ((start + lead as i64).max(0) as usize).min(cap - 1);
                Resolved::Def(s, span.min(cap - s).max(1))
            }
            Axis::Auto { span } => Resolved::Auto(span.clamp(1, cap)),
        }
    };
    let c: Vec<Resolved> = cols.iter().map(|&a| absolute(a, lead_c)).collect();
    let r: Vec<Resolved> = rows.iter().map(|&a| absolute(a, lead_r)).collect();
    let counts = (
        (lead_c + explicit_cols).min(cap),
        (lead_r + explicit_rows).min(cap),
    );

    // Column flow is row flow with the axes swapped.
    let (areas, (col_count, row_count)) = if flow.is_column() {
        let (areas, (a, b)) = place_rows(&r, &c, (counts.1, counts.0), flow.is_dense(), cap);
        let areas = areas
            .into_iter()
            .map(|a| Area {
                col: a.row,
                cols: a.rows,
                row: a.col,
                rows: a.cols,
            })
            .collect();
        (areas, (b, a))
    } else {
        place_rows(&c, &r, counts, flow.is_dense(), cap)
    };
    debug_assert_eq!(areas.len(), n);
    Placement {
        areas,
        columns: col_count.min(cap),
        rows: row_count.min(cap),
        lead_columns: lead_c,
        lead_rows: lead_r,
    }
}

/// §8.5 with rows as the major axis: `c` and `r` are the resolved columns and rows, `counts`
/// the initial (column, row) counts. Returns the areas and the final counts.
#[inline(never)]
fn place_rows(
    c: &[Resolved],
    r: &[Resolved],
    counts: (usize, usize),
    dense: bool,
    cap: usize,
) -> (Vec<Area>, (usize, usize)) {
    let n = c.len();
    let mut g = Grid {
        occ: Occupancy::default(),
        areas: vec![Area::default(); n],
        col_count: counts.0,
        row_count: counts.1,
    };

    // Step 1: both axes definite.
    for i in 0..n {
        if let (Resolved::Def(col, cn), Resolved::Def(row, rn)) = (c[i], r[i]) {
            g.place(
                i,
                Area {
                    col,
                    cols: cn,
                    row,
                    rows: rn,
                },
            );
        }
    }
    // Step 2: a definite row, an automatic column. A cursor per row keeps these items in order
    // (dense: every item searches from the first column).
    let mut row_cursor: HashMap<usize, usize> = HashMap::new();
    for i in 0..n {
        if let (Resolved::Auto(cn), Resolved::Def(row, rn)) = (c[i], r[i]) {
            let mut col = if dense {
                0
            } else {
                row_cursor.get(&row).copied().unwrap_or(0)
            };
            while col + cn <= cap {
                match g.occ.conflict(row, rn, col, cn) {
                    Some(next) => col = next,
                    None => break,
                }
            }
            let col = col.min(cap - cn);
            row_cursor.insert(row, col + cn);
            g.place(
                i,
                Area {
                    col,
                    cols: cn,
                    row,
                    rows: rn,
                },
            );
        }
    }
    // Step 3: the implicit grid has room for the widest item without a definite column.
    for ax in c {
        if let Resolved::Auto(cn) = ax {
            g.col_count = g.col_count.max(*cn);
        }
    }
    g.col_count = g.col_count.min(cap);
    // Step 4: the rest, with the auto-placement cursor (dense: reset for every item).
    let (mut cr, mut cc) = (0usize, 0usize);
    for i in 0..n {
        match (c[i], r[i]) {
            (Resolved::Def(col, cn), Resolved::Auto(rn)) => {
                if dense {
                    cr = 0;
                } else if col < cc {
                    cr += 1;
                }
                cc = col;
                while cr + rn <= cap && g.occ.conflict(cr, rn, col, cn).is_some() {
                    cr += 1;
                }
                cr = cr.min(cap - rn);
                g.place(
                    i,
                    Area {
                        col,
                        cols: cn,
                        row: cr,
                        rows: rn,
                    },
                );
            }
            (Resolved::Auto(cn), Resolved::Auto(rn)) => {
                if dense {
                    cr = 0;
                    cc = 0;
                }
                loop {
                    let mut col = cc;
                    let mut found = None;
                    while col + cn <= g.col_count {
                        match g.occ.conflict(cr, rn, col, cn) {
                            Some(next) => col = next,
                            None => {
                                found = Some(col);
                                break;
                            }
                        }
                    }
                    if let Some(col) = found {
                        cc = col;
                        g.place(
                            i,
                            Area {
                                col,
                                cols: cn,
                                row: cr,
                                rows: rn,
                            },
                        );
                        break;
                    }
                    cr += 1;
                    cc = 0;
                    if cr + rn > cap {
                        // The grid is full: the item goes to the last row (overlapping).
                        cr = cap - rn;
                        let cols = cn.min(g.col_count.max(1));
                        g.place(
                            i,
                            Area {
                                col: 0,
                                cols,
                                row: cr,
                                rows: rn,
                            },
                        );
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    (g.areas, (g.col_count, g.row_count))
}

/// The tracks of the implicit grid: `lead` implicit tracks, the explicit ones, then implicit
/// ones up to `total`. Implicit tracks cycle through `auto`; the cycle is anchored at the
/// explicit grid's edge on both sides (CSS Grid 1 §7.6).
fn track_list<'a>(
    explicit: &Tracks<'a>,
    auto: &[TrackSize],
    lead: usize,
    total: usize,
) -> Tracks<'a> {
    if let (0, Cow::Borrowed(tracks)) = (lead, explicit)
        && total <= tracks.len()
    {
        return Cow::Borrowed(&tracks[..total]);
    }
    let auto_at = |i: usize| auto.get(i).cloned().unwrap_or(TrackSize::AUTO);
    (0..total)
        .map(|i| {
            if i < lead {
                let k = lead - i;
                if auto.is_empty() {
                    TrackSize::AUTO
                } else {
                    auto_at((auto.len() - k % auto.len()) % auto.len())
                }
            } else if let Some(t) = explicit.get(i - lead) {
                t.clone()
            } else if auto.is_empty() {
                TrackSize::AUTO
            } else {
                auto_at((i - lead - explicit.len()) % auto.len())
            }
        })
        .collect()
}

// ------------------------------------------------------------------------------- explicit grid

/// Most line names the explicit grid of one axis keeps after `repeat()` expansion.
pub(crate) const MAX_EXPANDED_LINE_NAMES: usize = 10_000;

/// The track sizes of an axis: those of the style itself, or a list made from them.
type Tracks<'a> = Cow<'a, [TrackSize]>;

/// The explicit grid of one axis: its tracks, its lines and the repeated tracks that collapse
/// when empty (`auto-fit`).
pub(crate) struct AxisTemplate<'a> {
    /// Those of the style itself unless something is repeated in between: grids inside each
    /// other are measured again and again, each with up to thousands of tracks.
    pub tracks: Tracks<'a>,
    pub lines: AxisLines,
    /// Track indices (in the explicit grid) of the `auto-fit` repetitions.
    pub fit: Option<Range<usize>>,
    /// The number of repetitions of the auto repeat, if there is one.
    pub repeats: usize,
}

/// The size a track breadth counts for in an auto repeat, when it has a definite size:
/// `None` for an intrinsic breadth.
fn breadth_repeat_size(b: &TrackBreadth, avail: f32) -> Option<f64> {
    match b {
        TrackBreadth::Length(lp) => Some(f64::from(resolve_lp(lp, avail))),
        TrackBreadth::CalcSize(cs) => {
            let mut percent_auto = false;
            let (f, plan) = calc_size_fun(cs, Some(avail), &mut percent_auto, false);
            let Fun::Fixed(v) = f else {
                return None;
            };
            let v = plan.map_or(v, |p| p.eval(avail, v));
            Some(f64::from(non_negative(finite(v))))
        }
        _ => None,
    }
}

/// The size an auto repeat counts for (§7.2.3.2): the maximum if it is definite, else the
/// minimum; `avail` resolves percentages.
fn repeat_size(t: &TrackSize, avail: f32) -> f64 {
    breadth_repeat_size(&t.max, avail)
        .or_else(|| breadth_repeat_size(&t.min, avail))
        .unwrap_or(0.0)
        .max(0.0)
}

/// Whether a `calc-size()` track breadth has a definite basis (a length-percentage or `any`,
/// or a nested basis that does). Bounded to the CSS nesting cap of 8.
fn calc_size_definite(cs: &CalcSize, depth: usize) -> bool {
    if depth > MAX_CALC_TRACK_DEPTH {
        return false;
    }
    match &cs.basis {
        CalcSizeBasis::Length(_) | CalcSizeBasis::Any => true,
        CalcSizeBasis::CalcSize(inner) => calc_size_definite(inner, depth + 1),
        _ => false,
    }
}

/// Whether a track has a definite size (§7.2.3.2): a length or percentage (a flex track never
/// reaches an auto repeat, see `lode-css`), or a `calc-size()` with a definite basis.
fn is_definite(t: &TrackSize) -> bool {
    let definite = |b: &TrackBreadth| match b {
        TrackBreadth::Length(_) => true,
        TrackBreadth::CalcSize(cs) => calc_size_definite(cs, 0),
        _ => false,
    };
    definite(&t.max) || definite(&t.min)
}

/// CSS Grid 3 §3.1.1: the size each track of an auto repeat with content-sized tracks counts
/// for, per entry of one repetition, from the items' content. Explicit item placement is
/// ignored (§7.2.3.2), so item `i` is auto-placed at track `i`: it reaches entry
/// `(i - at) % len` of the repeat (`at` tracks precede it), and an entry takes the largest
/// max-content contribution along the grid axis among its items. That is the size the track
/// would get alongside its items, as an approximation of the spec's hypothetical size.
/// `None` when there is no auto repeat or every track of it has a definite size.
#[inline(never)]
pub(crate) fn hypothetical_repeat(
    extra: Option<&TemplateExtra>,
    contributions: impl Iterator<Item = f32>,
) -> Option<Vec<f64>> {
    let rep = extra?.repeat.as_ref()?;
    let len = rep.tracks.len().max(1);
    if rep.tracks.iter().all(is_definite) {
        return None;
    }
    let mut sizes = vec![0.0f64; len];
    for (i, c) in contributions.enumerate() {
        let Some(rest) = i.checked_sub(rep.at) else {
            continue;
        };
        let e = &mut sizes[rest % len];
        *e = e.max(f64::from(finite(non_negative(c))));
    }
    // A content-sized `calc-size()` track still transforms its hypothetical size (the maximum
    // breadth's calculation if it has one, else the minimum breadth's).
    for (e, size) in sizes.iter_mut().enumerate() {
        let Some(t) = rep.tracks.get(e) else {
            continue;
        };
        let cs = match (&t.max, &t.min) {
            (TrackBreadth::CalcSize(cs), _) | (_, TrackBreadth::CalcSize(cs)) => cs,
            _ => continue,
        };
        let mut percent_auto = false;
        let (_, plan) = calc_size_fun(cs, None, &mut percent_auto, false);
        if let Some(plan) = plan {
            *size = f64::from(plan.eval(0.0, finite(*size as f32)));
        }
    }
    Some(sizes)
}

/// §7.2.3.2: the number of repetitions of an auto repeat that fit in `avail` (1 when the size
/// is indefinite or even one repetition overflows), at most what the track cap allows.
fn repeat_count(
    tracks: &[TrackSize],
    extra: &TemplateExtra,
    avail: Option<f32>,
    gap: f32,
    hypothetical: Option<&[f64]>,
) -> usize {
    let Some(rep) = &extra.repeat else { return 1 };
    let len = rep.tracks.len().max(1);
    let room = (MAX_GRID_TEMPLATE_TRACKS.saturating_sub(tracks.len()) / len).max(1);
    let Some(avail) = avail.filter(|a| a.is_finite()) else {
        return 1;
    };
    let gap = f64::from(gap);
    let fixed: f64 = tracks.iter().map(|t| repeat_size(t, avail)).sum();
    // A track without a definite size counts for its hypothetical size, which the items'
    // content gives in a `grid-lanes` container (CSS Grid 3 §3.1.1, see
    // [`hypothetical_repeat`]); without one it counts for nothing.
    let each: f64 = rep
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            if is_definite(t) {
                repeat_size(t, avail)
            } else {
                hypothetical.and_then(|h| h.get(i).copied()).unwrap_or(0.0)
            }
        })
        .sum();
    if hypothetical.is_none() && rep.tracks.iter().any(|t| !is_definite(t)) {
        // Without the items' content a content-sized track has no size to count: one
        // repetition (a grid container, which measures no items before its rows are placed).
        return 1;
    }
    let outer = tracks.len() as f64;
    let num = f64::from(avail) - fixed - (outer - 1.0) * gap;
    let den = each + len as f64 * gap;
    if den <= 1e-6 {
        return room;
    }
    let k = (num / den).floor();
    if k.is_nan() || k < 1.0 {
        1
    } else {
        (k.min(room as f64) as usize).max(1)
    }
}

/// Builds the explicit grid of one axis from the template (`tracks` and `extra`), the areas
/// (`area_tracks` tracks, and the lines of the named areas) and the size the repeat fills.
/// `hypothetical` is the size of the repeat's tracks from the items' content, when it has
/// content-sized tracks (see [`hypothetical_repeat`]).
#[inline(never)]
pub(crate) fn axis_template<'a>(
    template: &'a [TrackSize],
    extra: Option<&TemplateExtra>,
    areas: Option<(&GridTemplateAreas, bool)>,
    avail: Option<f32>,
    gap: f32,
    hypothetical: Option<&[f64]>,
) -> AxisTemplate<'a> {
    let mut names: Vec<(usize, Arc<str>)> = Vec::new();
    let mut repeats = 0;
    let (tracks, fit) = match extra {
        Some(extra) => {
            let k = repeat_count(template, extra, avail, gap, hypothetical);
            let (at, len) = extra
                .repeat
                .as_ref()
                .map_or((0, 0), |r| (r.at, r.tracks.len()));
            let added = len * k;
            repeats = k;
            for (line, name, after) in &extra.names {
                if names.len() >= MAX_EXPANDED_LINE_NAMES {
                    break;
                }
                let moved = extra.repeat.is_some() && (*line > at || (*line == at && *after));
                names.push((if moved { line + added } else { *line }, name.clone()));
            }
            let mut tracks = Vec::with_capacity(template.len() + added);
            tracks.extend_from_slice(&template[..at.min(template.len())]);
            let mut fit = None;
            if let Some(rep) = &extra.repeat {
                for j in 0..k {
                    tracks.extend_from_slice(&rep.tracks);
                    for (line, name) in &rep.names {
                        if names.len() < MAX_EXPANDED_LINE_NAMES {
                            names.push((at + j * len + line, name.clone()));
                        }
                    }
                }
                if rep.fit {
                    fit = Some(at..at + added);
                }
            }
            tracks.extend_from_slice(&template[at.min(template.len())..]);
            (Cow::Owned(tracks), fit)
        }
        None => (Cow::Borrowed(template), None),
    };
    let area_tracks = areas.map_or(0, |(a, columns)| if columns { a.cols } else { a.rows });
    let mut lines = AxisLines::new(tracks.len().max(area_tracks));
    for (line, name) in names {
        lines.add(name, line);
    }
    if let Some((a, columns)) = areas {
        for area in &a.areas {
            let (s, e) = if columns {
                (area.col_start, area.col_end)
            } else {
                (area.row_start, area.row_end)
            };
            lines.add(Arc::from(format!("{}-start", area.name)), s);
            lines.add(Arc::from(format!("{}-end", area.name)), e);
        }
    }
    AxisTemplate {
        tracks,
        lines,
        fit,
        repeats,
    }
}

/// §7.2.3.2: removes the tracks of `fit` (explicit indices) that no item occupies, and moves
/// the items behind them up. Their gutters go with them. Returns their indices.
#[inline(never)]
fn collapse_tracks(
    areas: &mut [Area],
    defs: &mut Tracks<'_>,
    total: &mut usize,
    lead: usize,
    fit: &Range<usize>,
    columns: bool,
) -> Vec<usize> {
    let (start, end) = ((lead + fit.start).min(*total), (lead + fit.end).min(*total));
    if start >= end {
        return Vec::new();
    }
    // Difference array of the occupied tracks of the range.
    let mut diff = vec![0i32; end - start + 1];
    for a in areas.iter() {
        let (s, n) = if columns {
            (a.col, a.cols)
        } else {
            (a.row, a.rows)
        };
        let (s, e) = (s.max(start), (s + n).min(end));
        if s < e {
            diff[s - start] += 1;
            diff[e - start] -= 1;
        }
    }
    let mut at = 0;
    let mut collapsed_before = vec![0usize; end - start + 1];
    for i in 0..end - start {
        at += diff[i];
        collapsed_before[i + 1] = collapsed_before[i] + usize::from(at == 0);
    }
    let removed = collapsed_before[end - start];
    if removed == 0 {
        return Vec::new();
    }
    let shift = |i: usize| -> usize {
        if i <= start {
            0
        } else {
            collapsed_before[(i - start).min(end - start)]
        }
    };
    for a in areas.iter_mut() {
        let field = if columns { &mut a.col } else { &mut a.row };
        *field -= shift(*field);
    }
    let mut keep = Vec::with_capacity(defs.len() - removed);
    let mut out = Vec::with_capacity(removed);
    for (i, d) in defs.iter().enumerate() {
        let gone =
            i >= start && i < end && collapsed_before[i - start + 1] > collapsed_before[i - start];
        if gone {
            out.push(i);
        } else {
            keep.push(d.clone());
        }
    }
    *defs = Cow::Owned(keep);
    *total -= removed;
    out
}

/// Box Alignment 3 §5.2: how free space is distributed between the tracks.
#[derive(Copy, Clone, PartialEq)]
enum Distribute {
    Start,
    End,
    Center,
    /// `safe center` and `safe end`.
    SafeCenter,
    SafeEnd,
    Between,
    Around,
    Evenly,
}

fn distribute_of_justify(cs: &ComputedStyle) -> Distribute {
    match cs
        .justify_content
        .logical(true, cs.direction == lode_css::Direction::Rtl)
    {
        JustifyContent::Left | JustifyContent::Right => unreachable!(),
        JustifyContent::Normal
        | JustifyContent::Stretch
        | JustifyContent::FlexStart
        | JustifyContent::Start => Distribute::Start,
        JustifyContent::FlexEnd | JustifyContent::End => Distribute::End,
        JustifyContent::Center => Distribute::Center,
        JustifyContent::SafeCenter => Distribute::SafeCenter,
        JustifyContent::SafeEnd | JustifyContent::SafeFlexEnd => Distribute::SafeEnd,
        JustifyContent::SpaceBetween => Distribute::Between,
        JustifyContent::SpaceAround => Distribute::Around,
        JustifyContent::SpaceEvenly => Distribute::Evenly,
    }
}

fn distribute_of_align(a: AlignContent) -> Distribute {
    match a {
        AlignContent::Stretch
        | AlignContent::FlexStart
        | AlignContent::Start
        | AlignContent::Baseline => Distribute::Start,
        AlignContent::FlexEnd | AlignContent::End => Distribute::End,
        AlignContent::Center => Distribute::Center,
        AlignContent::SafeCenter => Distribute::SafeCenter,
        AlignContent::SafeEnd | AlignContent::SafeFlexEnd => Distribute::SafeEnd,
        AlignContent::SpaceBetween => Distribute::Between,
        AlignContent::SpaceAround => Distribute::Around,
        AlignContent::SpaceEvenly => Distribute::Evenly,
    }
}

/// The offset of the first track and the space added to every gap for `free` px of free space
/// over `n` tracks. The `space-*` values fall back to `start` when the space is not positive
/// (`space-between` with one track), `center` and `end` overflow on the start side.
fn distribute_free(d: Distribute, free: f32, n: usize) -> (f32, f32) {
    if n == 0 || !free.is_finite() {
        return (0.0, 0.0);
    }
    let nf = n as f32;
    match d {
        Distribute::Start => (0.0, 0.0),
        Distribute::End => (free, 0.0),
        Distribute::Center => (free / 2.0, 0.0),
        Distribute::SafeCenter if free > 0.0 => (free / 2.0, 0.0),
        Distribute::SafeEnd if free > 0.0 => (free, 0.0),
        Distribute::Between if free > 0.0 && n > 1 => (0.0, free / (nf - 1.0)),
        Distribute::Around if free > 0.0 => (free / nf / 2.0, free / nf),
        Distribute::Evenly if free > 0.0 => (free / (nf + 1.0), free / (nf + 1.0)),
        _ => (0.0, 0.0),
    }
}

/// The offsets of the tracks with `justify-content` / `align-content` applied: `free` is the
/// container's size minus the tracks and gaps.
fn distributed_offsets(sizes: &[f32], gap: f32, d: Distribute, container: f32) -> Vec<f32> {
    let (_, total) = offsets(sizes, gap);
    let (lead, between) = distribute_free(d, container - total, sizes.len());
    let (mut pos, _) = offsets(sizes, gap + between);
    for p in &mut pos {
        *p = finite(*p + lead);
    }
    pos
}

// ---------------------------------------------------------------------------------- track sizing

/// A track sizing function (§7.2).
#[derive(Copy, Clone, Debug, PartialEq)]
enum Fun {
    Fixed(f32),
    Auto,
    MinContent,
    MaxContent,
    Flex(f32),
}

impl Fun {
    fn intrinsic(self) -> bool {
        matches!(self, Fun::Auto | Fun::MinContent | Fun::MaxContent)
    }
}

/// A track while it is sized: its sizing functions, base size and growth limit (infinite until
/// decided).
#[derive(Copy, Clone, Debug)]
struct Trk {
    fit_cap: f32,
    min: Fun,
    max: Fun,
    base: f32,
    limit: f32,
    /// The growth limit was infinite before the min-content step of the current items: it takes
    /// space in their max-content step as if it still were ("infinitely growable", §11.5).
    growable: bool,
}

impl Trk {
    fn flexible(&self) -> Option<f32> {
        match self.max {
            Fun::Flex(f) => Some(f),
            _ => None,
        }
    }
}

/// An item's contributions along one axis (margin box sizes, px).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub(crate) struct Contrib {
    pub min_content: f32,
    pub max_content: f32,
    /// The content-box part of the content-based minimum size (the size suggestion of §6.6),
    /// before the clamp to a fixed track maximum is applied.
    pub auto_content: f32,
    /// Border, padding and margin, added to the minimum contribution after that clamp.
    pub edges: f32,
    /// The minimum contribution otherwise (`min-*` value, or 0 content for a clipping item).
    pub minimum_other: f32,
    /// `min-*` is `auto` and the item does not clip: the automatic minimum size may apply.
    pub auto_min: bool,
    /// The preferred size in this axis is definite: the minimum contribution is the item's
    /// min-content contribution (§11.5), not its automatic minimum.
    pub preferred_definite: bool,
}

/// An item as the sizing sees it: the tracks it spans and its contributions.
#[derive(Copy, Clone, Debug)]
pub(crate) struct SItem {
    pub start: usize,
    pub span: usize,
    pub c: Contrib,
}

/// What the tracks are sized to (§11.1).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Space {
    Definite(f32),
    MinContent,
    MaxContent,
}

/// Deepest nested `calc-size()` basis in one track breadth (the CSS cap is 8).
const MAX_CALC_TRACK_DEPTH: usize = 8;

/// The calculations of a `calc-size()` track breadth, innermost basis first. The basis maps
/// to a track sizing function ([`Fun`]); each layer transforms the size that function gives.
/// The plan is applied once: to the base size for a minimum breadth and to the growth limit
/// for a maximum breadth.
#[derive(Clone, Debug)]
struct CalcPlan {
    layers: Vec<Arc<CalcSize>>,
}

impl CalcPlan {
    /// The value after every layer, with `size` standing for `basis` and percentages resolved
    /// against `percent_base`, floored at 0 and clamped to the coordinate range.
    fn eval(&self, percent_base: f32, basis: f32) -> f32 {
        let mut v = basis;
        for layer in &self.layers {
            v = layer.resolve(Some(percent_base), v).unwrap_or(0.0);
        }
        non_negative(finite(v))
    }
}

/// Whether the innermost basis of a `calc-size()` is `fit-content` (bounded by nesting depth).
fn fit_content_basis(cs: &CalcSize, depth: usize) -> bool {
    if depth > MAX_CALC_TRACK_DEPTH {
        return false;
    }
    match &cs.basis {
        CalcSizeBasis::FitContent => true,
        CalcSizeBasis::CalcSize(inner) => fit_content_basis(inner, depth + 1),
        _ => false,
    }
}

/// Resolves a `calc-size()` track breadth into the sizing function of its basis and the
/// calculation that transforms it. A definite basis is evaluated here, once; an intrinsic
/// basis keeps the plan for [`apply_calc_plans`]. A `calc-size()` basis nests at most 8 deep.
fn calc_size_fun(
    cs: &Arc<CalcSize>,
    avail: Option<f32>,
    percent_auto: &mut bool,
    min: bool,
) -> (Fun, Option<CalcPlan>) {
    let mut layers = Vec::new();
    let f = calc_size_basis_fun(cs, avail, percent_auto, min, 0, &mut layers);
    if layers.is_empty() {
        return (f, None);
    }
    let plan = CalcPlan { layers };
    match f {
        Fun::Fixed(v) => (Fun::Fixed(plan.eval(avail.unwrap_or(0.0), v)), None),
        _ => (f, Some(plan)),
    }
}

/// The basis `Fun` of a `calc-size()` (recursing into a nested basis) and its layers.
fn calc_size_basis_fun(
    cs: &Arc<CalcSize>,
    avail: Option<f32>,
    percent_auto: &mut bool,
    min: bool,
    depth: usize,
    layers: &mut Vec<Arc<CalcSize>>,
) -> Fun {
    if depth > MAX_CALC_TRACK_DEPTH {
        return Fun::Auto;
    }
    let f = match &cs.basis {
        // `auto` and `stretch` take the grid container's content box when it is definite,
        // else the track's content.
        CalcSizeBasis::Auto | CalcSizeBasis::Stretch => match avail {
            Some(a) => Fun::Fixed(non_negative(a)),
            None => Fun::Auto,
        },
        CalcSizeBasis::MinContent => Fun::MinContent,
        CalcSizeBasis::MaxContent => Fun::MaxContent,
        // A `fit-content` basis sizes like the `fit-content(100%)` track function: an
        // automatic minimum and a maximum capped at the available space.
        CalcSizeBasis::FitContent if min => Fun::Auto,
        CalcSizeBasis::FitContent => Fun::MaxContent,
        CalcSizeBasis::Any => Fun::Fixed(0.0),
        CalcSizeBasis::Length(lp) => match lp {
            LengthPercentage::Px(p) => Fun::Fixed(non_negative(*p)),
            _ => match avail {
                Some(a) => Fun::Fixed(resolve_lp(lp, a)),
                None => {
                    *percent_auto = true;
                    Fun::Auto
                }
            },
        },
        CalcSizeBasis::CalcSize(inner) => {
            calc_size_basis_fun(inner, avail, percent_auto, min, depth + 1, layers)
        }
    };
    layers.push(cs.clone());
    f
}

fn fun_of(
    b: &TrackBreadth,
    avail: Option<f32>,
    percent_auto: &mut bool,
    min: bool,
) -> (Fun, Option<CalcPlan>) {
    match b {
        TrackBreadth::Length(LengthPercentage::Px(p)) => (Fun::Fixed(non_negative(*p)), None),
        TrackBreadth::Length(lp) => match avail {
            Some(a) => (Fun::Fixed(resolve_lp(lp, a)), None),
            None => {
                *percent_auto = true;
                (Fun::Auto, None)
            }
        },
        TrackBreadth::Fr(f) if !min => (Fun::Flex(non_negative(*f)), None),
        TrackBreadth::Fr(_) | TrackBreadth::Auto => (Fun::Auto, None),
        TrackBreadth::MinContent => (Fun::MinContent, None),
        TrackBreadth::MaxContent | TrackBreadth::FitContent(_) => (Fun::MaxContent, None),
        TrackBreadth::CalcSize(cs) => calc_size_fun(cs, avail, percent_auto, min),
    }
}

/// The deferred `calc-size()` calculations of one track's two breadths.
struct TrackCalcs {
    min: Option<CalcPlan>,
    max: Option<CalcPlan>,
}

/// §11.4: the initial base sizes and growth limits. The flag says whether a percentage met an
/// indefinite size and was treated as `auto`.
fn init_tracks(defs: &[TrackSize], avail: Option<f32>) -> (Vec<Trk>, bool, Vec<TrackCalcs>) {
    let mut percent_auto = false;
    let mut tracks = Vec::with_capacity(defs.len());
    let mut calcs = Vec::with_capacity(defs.len());
    for d in defs {
        let (min, min_plan) = fun_of(&d.min, avail, &mut percent_auto, true);
        let (max, max_plan) = fun_of(&d.max, avail, &mut percent_auto, false);
        let base = if let Fun::Fixed(v) = min { v } else { 0.0 };
        let limit = if let Fun::Fixed(v) = max {
            v.max(base)
        } else {
            f32::INFINITY
        };
        // The automatic minimum can exceed the fit-content maximum.
        // Revisit a percentage cap when the axis becomes definite.
        let fit_cap = match &d.max {
            TrackBreadth::FitContent(LengthPercentage::Px(p)) => non_negative(*p),
            TrackBreadth::FitContent(lp) => match avail {
                Some(a) => non_negative(resolve_lp(lp, a)),
                None => {
                    percent_auto = true;
                    f32::INFINITY
                }
            },
            TrackBreadth::CalcSize(cs) if fit_content_basis(cs, 0) => match avail {
                Some(a) => non_negative(a),
                None => {
                    percent_auto = true;
                    f32::INFINITY
                }
            },
            _ => f32::INFINITY,
        };
        tracks.push(Trk {
            fit_cap,
            min,
            max,
            base,
            limit,
            growable: false,
        });
        calcs.push(TrackCalcs {
            min: min_plan,
            max: max_plan,
        });
    }
    (tracks, percent_auto, calcs)
}

/// Applies the deferred `calc-size()` calculations of intrinsic bases once each: a minimum
/// breadth transforms the base size, a maximum breadth the finite growth limit. An infinite
/// growth limit has no basis size yet and is left alone.
fn apply_calc_plans(tracks: &mut [Trk], calcs: &[TrackCalcs], avail: Option<f32>) {
    let pct = avail.unwrap_or(0.0);
    for (t, c) in tracks.iter_mut().zip(calcs) {
        let (base, limit) = (t.base, t.limit);
        if t.max.intrinsic()
            && limit.is_finite()
            && let Some(plan) = &c.max
        {
            t.limit = plan.eval(pct, limit);
        }
        if t.min.intrinsic()
            && let Some(plan) = &c.min
        {
            t.base = plan.eval(pct, base);
        }
        if t.limit < t.base {
            t.limit = t.base;
        }
    }
}

/// The minimum contribution of `it` (§11.5 and §6.6): when the item's preferred size is
/// definite it is the min-content contribution; otherwise the used minimum size as preferred
/// size. With `min-*: auto` that is the content-based minimum size, which only applies for an
/// item that spans an `auto`-minimum track and, when it spans several tracks, no flexible one.
/// Its content-box suggestion is clamped to the stretch fit into the grid area's maximum size
/// when every spanned track has a fixed maximum (the sum of those maxima and the gutters);
/// border, padding and margin are added after that clamp.
fn minimum(tracks: &[Trk], it: &SItem, gap: f32) -> f32 {
    if it.c.preferred_definite {
        return it.c.min_content;
    }
    if it.c.auto_min {
        let sp = &tracks[it.start..it.start + it.span];
        let applies = sp.iter().any(|t| t.min == Fun::Auto)
            && (it.span == 1 || !sp.iter().any(|t| t.flexible().is_some()));
        if applies {
            let mut room = gap * (it.span - 1) as f32;
            let mut fixed = true;
            for t in sp {
                match t.max {
                    Fun::Fixed(v) => room += v,
                    _ => {
                        fixed = false;
                        break;
                    }
                }
            }
            let content = if fixed {
                it.c.auto_content.min(room)
            } else {
                it.c.auto_content
            };
            return finite(non_negative(content) + it.c.edges);
        }
    }
    it.c.minimum_other
}

/// Splits `space` equally over the `eligible` tracks, none getting more than its cap (the
/// water-filling of §11.5.1 "distribute space up to limits").
fn distribute_equal(caps: &[f32], eligible: &[bool], space: f32) -> Vec<f32> {
    let mut out = vec![0.0f32; caps.len()];
    let mut idx: Vec<usize> = (0..caps.len()).filter(|&i| eligible[i]).collect();
    idx.sort_by(|&a, &b| caps[a].total_cmp(&caps[b]));
    let mut remaining = space;
    for (pos, &i) in idx.iter().enumerate() {
        let share = remaining / (idx.len() - pos) as f32;
        if caps[i] <= share {
            out[i] = caps[i];
            remaining -= caps[i];
        } else {
            for &j in &idx[pos..] {
                out[j] = share;
            }
            break;
        }
    }
    out
}

#[derive(Copy, Clone, PartialEq)]
enum Target {
    Base,
    Limit,
}

#[derive(Copy, Clone, PartialEq)]
enum Which {
    Minimum,
    MinContent,
    MaxContent,
}

/// One distribution step of §11.5 for the items `group` (all of one span): which tracks are
/// affected, what they distribute to and which contribution counts.
#[derive(Copy, Clone)]
struct Phase {
    target: Target,
    which: Which,
    affected: fn(&Trk) -> bool,
    /// Spanning flexible tracks: only these tracks are affected, in proportion to their factors.
    weighted: bool,
}

/// The tracks that take space beyond the growth limits (§11.5.1 step 3).
fn secondary(t: &Trk, which: Which) -> bool {
    match which {
        Which::Minimum => t.max.intrinsic(),
        Which::MinContent => t.max == Fun::MinContent,
        Which::MaxContent => t.max == Fun::MaxContent,
    }
}

#[inline(never)]
fn run_phase(
    tracks: &mut [Trk],
    items: &[SItem],
    group: &[usize],
    gap: f32,
    ph: Phase,
    planned: &mut [f32],
    work: &mut usize,
) {
    for &i in group {
        let it = &items[i];
        if *work > MAX_GRID_WORK {
            break;
        }
        *work += it.span;
        let range = it.start..it.start + it.span;
        let sp = &tracks[range.clone()];
        let contribution = match ph.which {
            Which::Minimum => minimum(tracks, it, gap),
            Which::MinContent => it.c.min_content,
            Which::MaxContent => it.c.max_content,
        };
        let size_of = |t: &Trk| match ph.target {
            Target::Base => t.base,
            Target::Limit if t.limit.is_finite() => t.limit,
            Target::Limit => t.base,
        };
        let sum: f32 = sp.iter().map(size_of).sum::<f32>() + gap * (it.span - 1) as f32;
        let extra = contribution - sum;
        if extra.is_nan() || extra <= 0.0 || !extra.is_finite() {
            continue;
        }
        let eligible: Vec<bool> = sp.iter().map(|t| (ph.affected)(t)).collect();
        let count = eligible.iter().filter(|e| **e).count();
        if count == 0 {
            continue;
        }
        let inc: Vec<f32> = if ph.weighted {
            let total: f32 = sp
                .iter()
                .zip(&eligible)
                .filter(|(_, e)| **e)
                .map(|(t, _)| t.flexible().unwrap_or(0.0))
                .sum();
            sp.iter()
                .zip(&eligible)
                .map(|(t, e)| match (e, total > 0.0) {
                    (true, true) => extra * t.flexible().unwrap_or(0.0) / total,
                    (true, false) => extra / count as f32,
                    _ => 0.0,
                })
                .collect()
        } else {
            let caps: Vec<f32> = sp
                .iter()
                .map(|t| match ph.target {
                    Target::Base => (t.limit - t.base).max(0.0),
                    // Only the unlimited tracks, unless there are none.
                    Target::Limit if t.limit.is_finite() && !t.growable => 0.0,
                    Target::Limit => (t.fit_cap - size_of(t)).max(0.0),
                })
                .collect();
            let mut inc = distribute_equal(&caps, &eligible, extra);
            let rest = extra - inc.iter().sum::<f32>();
            if rest > 1e-4 && ph.target == Target::Limit {
                // To every affected track, up to its `fit-content()` argument.
                let caps: Vec<f32> = sp
                    .iter()
                    .zip(&inc)
                    .map(|(t, v)| (t.fit_cap - size_of(t) - v).max(0.0))
                    .collect();
                for (v, more) in inc.iter_mut().zip(distribute_equal(&caps, &eligible, rest)) {
                    *v += more;
                }
            } else if rest > 1e-4 {
                // Space beyond the limits: to the tracks with a matching intrinsic maximum, or
                // else to every affected track.
                let pick: Vec<bool> = sp
                    .iter()
                    .zip(&eligible)
                    .map(|(t, e)| *e && secondary(t, ph.which))
                    .collect();
                let pick = if pick.iter().any(|p| *p) {
                    pick
                } else {
                    eligible.clone()
                };
                let k = pick.iter().filter(|p| **p).count() as f32;
                for (v, p) in inc.iter_mut().zip(&pick) {
                    if *p {
                        *v += rest / k;
                    }
                }
            }
            inc
        };
        for (off, v) in inc.iter().enumerate() {
            let slot = &mut planned[it.start + off];
            *slot = slot.max(*v);
        }
    }
    for &i in group {
        let it = &items[i];
        for t in it.start..it.start + it.span {
            let p = std::mem::take(&mut planned[t]);
            let tr = &mut tracks[t];
            // An affected infinite growth limit becomes finite even when nothing is added.
            let decided = ph.target == Target::Limit && !tr.limit.is_finite() && (ph.affected)(tr);
            if p > 0.0 || decided {
                match ph.target {
                    Target::Base => tr.base = finite(tr.base + p),
                    Target::Limit => {
                        let from = if tr.limit.is_finite() {
                            tr.limit
                        } else {
                            tr.growable = true;
                            tr.base
                        };
                        tr.limit = finite(from + p).min(tr.fit_cap).max(tr.base);
                    }
                }
            }
        }
    }
}

/// §11.5: base sizes and growth limits from the items.
#[inline(never)]
fn resolve_intrinsic(tracks: &mut [Trk], items: &[SItem], gap: f32, work: &mut usize) {
    let n = tracks.len();
    // Step 2: items that span one track. A track without any keeps its infinite growth limit, so
    // that the items spanning it grow it rather than a track that has items of its own.
    let mut min_acc = vec![0.0f32; n];
    let mut max_acc = vec![f32::NEG_INFINITY; n];
    for it in items.iter().filter(|i| i.span == 1) {
        let t = &tracks[it.start];
        let m = match t.min {
            Fun::Auto => minimum(tracks, it, gap),
            Fun::MinContent => it.c.min_content,
            Fun::MaxContent => it.c.max_content,
            _ => 0.0,
        };
        let x = match t.max {
            Fun::MinContent => it.c.min_content,
            Fun::Auto | Fun::MaxContent => it.c.max_content,
            _ => 0.0,
        };
        min_acc[it.start] = min_acc[it.start].max(m);
        max_acc[it.start] = max_acc[it.start].max(x);
    }
    for (i, t) in tracks.iter_mut().enumerate() {
        if t.min.intrinsic() {
            t.base = finite(t.base.max(min_acc[i]));
        }
        if matches!(t.max, Fun::Auto | Fun::MinContent | Fun::MaxContent)
            && max_acc[i] > f32::NEG_INFINITY
        {
            t.limit = finite(max_acc[i]).min(t.fit_cap);
        }
        t.limit = t.limit.max(t.base);
    }
    // Step 3: items that span several tracks, by increasing span; those that cross a flexible
    // track last, all together.
    let mut planned = vec![0.0f32; n];
    let mut order: Vec<usize> = (0..items.len()).filter(|&i| items[i].span > 1).collect();
    order.sort_by_key(|&i| items[i].span);
    let crosses_flex = |it: &SItem| {
        tracks[it.start..it.start + it.span]
            .iter()
            .any(|t| t.flexible().is_some())
    };
    let (flex_items, plain): (Vec<usize>, Vec<usize>) =
        order.iter().partition(|&&i| crosses_flex(&items[i]));
    let mut at = 0;
    while at < plain.len() {
        let span = items[plain[at]].span;
        let end = at
            + plain[at..]
                .iter()
                .take_while(|&&i| items[i].span == span)
                .count();
        let group = &plain[at..end];
        at = end;
        let phases = [
            Phase {
                target: Target::Base,
                which: Which::Minimum,
                affected: |t| t.min.intrinsic(),
                weighted: false,
            },
            Phase {
                target: Target::Base,
                which: Which::MinContent,
                affected: |t| matches!(t.min, Fun::MinContent | Fun::MaxContent),
                weighted: false,
            },
            Phase {
                target: Target::Base,
                which: Which::MaxContent,
                // Tracks with an `auto` minimum too under a max-content constraint (§11.5), but
                // there the maximizing step grows them to the same sizes.
                affected: |t| t.min == Fun::MaxContent,
                weighted: false,
            },
            Phase {
                target: Target::Limit,
                which: Which::MinContent,
                affected: |t| t.max.intrinsic(),
                weighted: false,
            },
            Phase {
                target: Target::Limit,
                which: Which::MaxContent,
                affected: |t| matches!(t.max, Fun::Auto | Fun::MaxContent),
                weighted: false,
            },
        ];
        for (k, ph) in phases.iter().enumerate() {
            if k == 3 {
                // A growth limit below its base size follows the base size.
                for t in tracks.iter_mut() {
                    t.limit = t.limit.max(t.base);
                    t.growable = false;
                }
            }
            run_phase(tracks, items, group, gap, *ph, &mut planned, work);
        }
    }
    // Step 4: items that cross a flexible track raise the flexible tracks only.
    for ph in [
        Phase {
            target: Target::Base,
            which: Which::Minimum,
            affected: |t| t.flexible().is_some() && t.min.intrinsic(),
            weighted: true,
        },
        Phase {
            target: Target::Base,
            which: Which::MinContent,
            affected: |t| {
                t.flexible().is_some() && matches!(t.min, Fun::MinContent | Fun::MaxContent)
            },
            weighted: true,
        },
        Phase {
            target: Target::Base,
            which: Which::MaxContent,
            affected: |t| t.flexible().is_some() && t.min == Fun::MaxContent,
            weighted: true,
        },
    ] {
        run_phase(tracks, items, &flex_items, gap, ph, &mut planned, work);
    }
    // Step 5: what is still unlimited stops at its base size.
    for t in tracks.iter_mut() {
        if !t.limit.is_finite() || t.limit < t.base {
            t.limit = t.base;
        }
    }
}

/// §11.7.1: the size of an `fr` that makes the flexible tracks of `range` fill `space`.
fn find_fr(tracks: &[Trk], range: Range<usize>, space: f32, work: &mut usize) -> f32 {
    let mut flexible: Vec<usize> = range
        .clone()
        .filter(|&i| tracks[i].flexible().is_some())
        .collect();
    let mut inflexible: f32 = range
        .filter(|&i| tracks[i].flexible().is_none())
        .map(|i| tracks[i].base)
        .sum();
    loop {
        if flexible.is_empty() {
            return 0.0;
        }
        *work += flexible.len();
        let sum: f32 = flexible
            .iter()
            .map(|&i| tracks[i].flexible().unwrap_or(0.0))
            .sum::<f32>()
            .max(1.0);
        let hypothetical = (space - inflexible) / sum;
        if *work > MAX_GRID_WORK {
            return non_negative(hypothetical);
        }
        let before = flexible.len();
        flexible.retain(|&i| {
            let t = &tracks[i];
            if hypothetical * t.flexible().unwrap_or(0.0) < t.base {
                inflexible += t.base;
                false
            } else {
                true
            }
        });
        if flexible.len() == before {
            return non_negative(hypothetical);
        }
    }
}

/// §11.6 to §11.8: maximizes, expands flexible tracks and stretches `auto` tracks.
#[inline(never)]
fn finish_tracks(
    tracks: &mut [Trk],
    items: &[SItem],
    gap: f32,
    space: Space,
    stretch: bool,
    work: &mut usize,
) {
    let gaps = gap * tracks.len().saturating_sub(1) as f32;
    let base_sum = |tracks: &[Trk]| -> f32 { tracks.iter().map(|t| t.base).sum() };
    // §11.6 Maximize tracks.
    match space {
        Space::Definite(a) => {
            let free = a - base_sum(tracks) - gaps;
            if free > 0.0 {
                let caps: Vec<f32> = tracks.iter().map(|t| (t.limit - t.base).max(0.0)).collect();
                let all = vec![true; tracks.len()];
                let inc = distribute_equal(&caps, &all, free);
                for (t, v) in tracks.iter_mut().zip(inc) {
                    t.base = finite(t.base + v);
                }
            }
        }
        Space::MaxContent => {
            for t in tracks.iter_mut() {
                t.base = t.base.max(t.limit);
            }
        }
        Space::MinContent => {}
    }
    // §11.7 Expand flexible tracks.
    if tracks.iter().any(|t| t.flexible().is_some()) {
        let fraction = match space {
            Space::MinContent => 0.0,
            Space::Definite(a) => find_fr(tracks, 0..tracks.len(), a - gaps, work),
            Space::MaxContent => {
                let mut f = 0.0f32;
                for t in tracks.iter() {
                    if let Some(factor) = t.flexible() {
                        f = f.max(if factor > 1.0 {
                            t.base / factor
                        } else {
                            t.base
                        });
                    }
                }
                for it in items {
                    let range = it.start..it.start + it.span;
                    if tracks[range.clone()].iter().any(|t| t.flexible().is_some()) {
                        let inner_gaps = gap * (it.span - 1) as f32;
                        f = f.max(find_fr(tracks, range, it.c.max_content - inner_gaps, work));
                    }
                }
                f
            }
        };
        for t in tracks.iter_mut() {
            if let Some(factor) = t.flexible() {
                t.base = finite(t.base.max(fraction * factor));
            }
        }
    }
    // §11.8 Stretch auto tracks.
    if let (true, Space::Definite(a)) = (stretch, space) {
        let free = a - base_sum(tracks) - gaps;
        let autos = tracks.iter().filter(|t| t.max == Fun::Auto).count();
        if free > 0.0 && autos > 0 {
            let share = free / autos as f32;
            for t in tracks.iter_mut().filter(|t| t.max == Fun::Auto) {
                t.base = finite(t.base + share);
            }
        }
    }
}

/// The sizes of the tracks `defs` for `items` (§11). The flag says whether a percentage was
/// treated as `auto` because `space` is not definite.
#[inline(never)]
pub(crate) fn size_tracks(
    defs: &[TrackSize],
    items: &[SItem],
    gap: f32,
    space: Space,
    stretch: bool,
    work: &mut usize,
) -> (Vec<f32>, bool) {
    let avail = match space {
        Space::Definite(a) => Some(a),
        _ => None,
    };
    let (mut tracks, percent_auto, calcs) = init_tracks(defs, avail);
    resolve_intrinsic(&mut tracks, items, gap, work);
    apply_calc_plans(&mut tracks, &calcs, avail);
    finish_tracks(&mut tracks, items, gap, space, stretch, work);
    (
        tracks.iter().map(|t| non_negative(t.base)).collect(),
        percent_auto,
    )
}

/// Offsets of the tracks from the start of the first one, and the total size.
fn offsets(sizes: &[f32], gap: f32) -> (Vec<f32>, f32) {
    let mut at = 0.0f32;
    let mut out = Vec::with_capacity(sizes.len());
    for s in sizes {
        out.push(finite(at));
        at = finite(at + s + gap);
    }
    let total = if sizes.is_empty() { 0.0 } else { at - gap };
    (out, non_negative(total))
}

/// The offset and size of the area covering tracks `start..start + span`.
fn extent(sizes: &[f32], pos: &[f32], start: usize, span: usize) -> (f32, f32) {
    let last = (start + span)
        .saturating_sub(1)
        .min(sizes.len().saturating_sub(1));
    let first = start.min(last);
    match (pos.get(first), pos.get(last), sizes.get(last)) {
        (Some(p), Some(q), Some(s)) => (*p, non_negative(q + s - p)),
        _ => (0.0, 0.0),
    }
}

// ----------------------------------------------------------------------------------------- items

/// The contributions of a box to the column sizing, from its content widths (`edges` and the
/// margins are added).
fn column_contribution(
    scrolls: bool,
    st: &ComputedStyle,
    intr: Intrinsic,
    ph: f32,
    margins: f32,
) -> Contrib {
    let edges = ph + margins;
    let definite = content_size(&st.width, None, ph, st.box_sizing);
    let (lo, hi) = size_limits(st, st.min_width.clone(), st.max_width.clone(), None, ph);
    let clamp = |v: f32| clamp_size(v, (lo, hi));
    let min_auto = matches!(st.min_width, LengthPercentageAuto::Auto);
    let minimum_other = finite(if min_auto { 0.0 } else { lo } + edges);
    let auto_min = min_auto && !scrolls;
    // The content size suggestion of the content-based minimum size is the min-content size,
    // clamped by a definite maximum size (§6.6). The specified size suggestion (the definite
    // preferred size) only matters when the preferred size is definite, where the minimum
    // contribution is the min-content contribution ([`minimum`]).
    let content_suggestion = non_negative(intr.min).min(hi);
    Contrib {
        min_content: finite(clamp(definite.unwrap_or(intr.min)) + edges),
        max_content: finite(clamp(definite.unwrap_or(intr.max)) + edges),
        auto_content: finite(content_suggestion),
        edges: finite(edges),
        minimum_other,
        auto_min,
        preferred_definite: definite.is_some(),
    }
}

/// The contributions of a laid-out box to the row sizing from its natural content heights
/// (`min_natural` for the min-content and automatic-minimum parts, `max_natural` for the
/// max-content part).
fn row_contribution_sizes(
    scrolls: bool,
    st: &ComputedStyle,
    min_natural: f32,
    max_natural: f32,
    pv: f32,
    margins: f32,
) -> Contrib {
    let edges = pv + margins;
    let definite = content_size(&st.height, None, pv, st.box_sizing);
    let (lo, hi) = size_limits(st, st.min_height.clone(), st.max_height.clone(), None, pv);
    let min_auto = matches!(st.min_height, LengthPercentageAuto::Auto);
    let minimum_other = finite(if min_auto { 0.0 } else { lo } + edges);
    let auto_min = min_auto && !scrolls;
    Contrib {
        min_content: finite(non_negative(min_natural) + edges),
        max_content: finite(non_negative(max_natural) + edges),
        auto_content: finite(non_negative(min_natural).min(hi)),
        edges: finite(edges),
        minimum_other,
        auto_min,
        preferred_definite: definite.is_some(),
    }
}

/// The contributions of a laid-out box to the row sizing: its natural content height.
fn row_contribution(
    scrolls: bool,
    st: &ComputedStyle,
    natural: f32,
    pv: f32,
    margins: f32,
) -> Contrib {
    row_contribution_sizes(scrolls, st, natural, natural, pv, margins)
}

/// A grid item while the container is laid out.
struct GItem<'b> {
    node: &'b BoxNode,
    area: Area,
    /// Margins (top, right, bottom, left); `None` is `auto`.
    margins: [Option<f32>; 4],
    /// Border plus padding of the four sides (left, right, top, bottom).
    ph: f32,
    pv: f32,
    ph_l: f32,
    ph_r: f32,
    pv_t: f32,
    pv_b: f32,
    intr: Intrinsic,
    col: Contrib,
    row: Contrib,
    justify: AlignItems,
    align: AlignItems,
    /// The item is a subgrid of a grid in the inline and in the block axis: it fills its area
    /// there whatever its own alignment, size and `auto` margins say (CSS Grid 2 §9).
    fills: (bool, bool),
    /// Used content width.
    width: f32,
    /// A percentage `height` / `min-height` / `max-height`: it needs its area's height.
    pct_height: bool,
    /// The baseline offset from the top of the margin box when the item takes part in its start
    /// row's first-baseline sharing group, and the shift (from the area's top) that lines it up.
    base: Option<f32>,
    shift: f32,
    /// The item's last baseline offset from the top of its margin box when it takes part in its
    /// start row's last-baseline sharing group, and that group's largest distance from a
    /// member's last baseline to the bottom of its margin box (the group sits against the
    /// row's block end).
    last_base: Option<f32>,
    last_group_after: f32,
    /// Content height of the item's layout at its used width with an auto height.
    natural: f32,
    /// The item's writing mode is orthogonal to the grid container's.
    orthogonal: bool,
    /// That layout, unless it was measured earlier in the pass (see
    /// [`BlockLayout::measure_auto`]).
    measured: Option<Box<Measured<'b>>>,
}

impl GItem<'_> {
    fn margin_sum(&self, a: usize, b: usize) -> f32 {
        self.margins[a].unwrap_or(0.0) + self.margins[b].unwrap_or(0.0)
    }
}

/// The used `fit-tolerance` of a `grid-lanes` container in px (CSS Grid 3 §4.2): `normal` is
/// 1em of the container's own font, a percentage is of the grid-axis content box `base` (`width`
/// in column lanes, as the grid axis is the inline axis; `height` in row lanes). Never negative
/// or non-finite (a length that is not counts 0, like every other length in layout).
fn lanes_tolerance(t: &FitTolerance, style: &ComputedStyle, base: f32) -> f32 {
    match t {
        FitTolerance::Normal => non_negative(finite(style.font_size)),
        FitTolerance::Infinite => f32::INFINITY,
        FitTolerance::Size(lp) => finite(resolve_lp(lp, base)),
    }
}

/// The lane run for one item of a `grid-lanes` container (CSS Grid 3 §4.4): the
/// run of `span` lanes (never past the last lane) with the lowest running position, where the
/// position of a run is the largest position of its lanes. Every run within `tolerance` of that
/// minimum ties (with `tolerance` 0, only the shortest runs); the item takes the first tied run
/// at or after the auto-placement `cursor`, else the first tied one — never by walking the runs
/// in order. `definite` is the first lane of an item with a definite `grid-row` /
/// `grid-column`, which fixes the run. Every candidate scan and every span is charged to
/// `work` ([`MAX_GRID_WORK`]); once it is spent the item goes into the first run (or its
/// definite one) without scanning. `windows` is scratch space.
fn lanes_place(
    running: &[f32],
    span: usize,
    definite: Option<usize>,
    cursor: usize,
    tolerance: f32,
    windows: &mut Vec<f32>,
    work: &mut usize,
) -> usize {
    let lanes = running.len();
    let last_start = lanes.saturating_sub(span);
    if let Some(d) = definite {
        *work = work.saturating_add(span);
        return d.min(last_start);
    }
    if *work >= MAX_GRID_WORK {
        return 0;
    }
    *work = work.saturating_add(lanes);
    // The running position of every run: a sliding-window maximum, O(lanes).
    windows.clear();
    let mut queue: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    for (i, &p) in running.iter().enumerate() {
        while queue.back().is_some_and(|&b| running[b] <= p) {
            queue.pop_back();
        }
        queue.push_back(i);
        if queue.front().is_some_and(|&f| f + span <= i) {
            queue.pop_front();
        }
        if i + 1 >= span
            && let Some(&f) = queue.front()
        {
            windows.push(running[f]);
        }
    }
    let lowest = windows.iter().copied().fold(f32::INFINITY, f32::min);
    // A run ties with the lowest one within the tolerance. `w - lowest` is 0 for the lowest run
    // and finite (the positions are), so an infinite tolerance ties every run, as §4.2 says.
    let tied = |s: &usize| windows.get(*s).is_some_and(|&w| w - lowest <= tolerance);
    (cursor..=last_start)
        .find(tied)
        .or_else(|| (0..=last_start).find(tied))
        .unwrap_or(0)
}

/// A track opening of a `grid-lanes` container (CSS Grid 3 §4.4): the space between two items
/// of a lane along the stacking axis. `before` is the item directly before the opening in that
/// axis (above it in column lanes, at its inline start in row lanes), whose alignment container
/// the opening bounds. The last opening of a lane is the open end of the lane (`end` = infinity):
/// its `start` is the lane's running position, gap included.
#[derive(Clone, Copy)]
struct Opening {
    start: f32,
    end: f32,
    before: Option<usize>,
}

/// The first path of adjacent track openings of the `span` lanes at `start_lane` that a
/// `needed` tall item fits into (CSS Grid 3 §4.4): the openings are tried in lane and
/// opening order (backtracking when a lane has none left), and the path's position is the
/// largest start position of its openings (its lowest running position), its end the lowest
/// end. Returns the position and the end (which is finite only when at least one opening is
/// bounded), with the chosen opening of every lane in `indices`. The search is charged to
/// `work` ([`MAX_GRID_WORK`]): one unit per opening it inspects, never one per space.
fn lanes_dense_path(
    openings: &[Vec<Opening>],
    start_lane: usize,
    span: usize,
    needed: f32,
    indices: &mut Vec<usize>,
    saved: &mut Vec<(f32, f32)>,
    work: &mut usize,
) -> Option<(f32, f32)> {
    indices.clear();
    indices.resize(span, 0);
    saved.clear();
    let (mut lo, mut hi) = (0.0f32, f32::INFINITY);
    let mut lane = 0usize;
    while lane < span {
        let ops = &openings[start_lane + lane];
        let mut found = None;
        while indices[lane] < ops.len() {
            if *work >= MAX_GRID_WORK {
                return None;
            }
            *work = work.saturating_add(1);
            let o = &ops[indices[lane]];
            let (l, h) = (lo.max(o.start), hi.min(o.end));
            if h - l >= needed {
                found = Some((l, h));
                break;
            }
            indices[lane] += 1;
        }
        match found {
            Some((l, h)) => {
                saved.push((lo, hi));
                (lo, hi) = (l, h);
                lane += 1;
            }
            None => {
                // No opening of this lane fits: undo the lane before it and try its next one.
                indices[lane] = 0;
                let &(plo, phi) = saved.last()?;
                saved.pop();
                (lo, hi) = (plo, phi);
                lane -= 1;
                indices[lane] += 1;
            }
        }
    }
    Some((lo, hi))
}

/// The free space an item moves by in the stacking axis (CSS Grid 3 §6.4): `flow-start` /
/// `flow-end` follow the fill direction, `center` takes half of it, and `stretch` / `baseline` /
/// `last baseline` stay at the start of the fill direction (no baseline alignment in the
/// stacking axis).
/// The space is measured from the fill start, so `start` and `end` swap with
/// `fill-reverse`.
fn lanes_align_shift(align: AlignItems, free: f32, fill_reverse: bool) -> f32 {
    match align.with_room(free) {
        AlignItems::FlowEnd => free,
        AlignItems::AnchorCenter | AlignItems::Center | AlignItems::SafeCenter => free / 2.0,
        AlignItems::Start | AlignItems::FlexStart | AlignItems::SelfStart | AlignItems::Left => {
            if fill_reverse {
                free
            } else {
                0.0
            }
        }
        AlignItems::End
        | AlignItems::FlexEnd
        | AlignItems::SafeEnd
        | AlignItems::SafeFlexEnd
        | AlignItems::SelfEnd
        | AlignItems::Right => {
            if fill_reverse {
                0.0
            } else {
                free
            }
        }
        AlignItems::FlowStart
        | AlignItems::Stretch
        | AlignItems::Baseline
        | AlignItems::LastBaseline => 0.0,
    }
}

/// Shared by ordinary grid and row lanes. Compute shifts before expanding
/// subgrid contributions, which need not have one entry per item.
fn row_lanes_baselines(items: &mut [GItem<'_>]) {
    // The largest first-baseline offset per start row; every member is shifted down to it,
    // and its row contribution grows by that shift so the row is tall enough (§11.5
    // "baseline-shared"). The last-baseline group of the row is sized the same way from its
    // block end: a member's row contribution grows by the largest distance between a
    // member's last baseline and the bottom of its margin box, minus the member's own.
    let rows = items.iter().map(|i| i.area.row + 1).max().unwrap_or(0);
    let mut group = vec![0.0f32; rows];
    let mut last_group = vec![0.0f32; rows];
    let outer = |it: &GItem| finite(non_negative(it.natural) + it.pv + it.margin_sum(0, 2));
    for it in items.iter() {
        if let Some(b) = it.base {
            group[it.area.row] = group[it.area.row].max(b);
        }
        if let Some(b) = it.last_base {
            last_group[it.area.row] = last_group[it.area.row].max(finite(outer(it) - b));
        }
    }
    for it in items.iter_mut() {
        let mut shift = 0.0f32;
        if let Some(b) = it.base {
            it.shift = non_negative(group[it.area.row] - b);
            shift = shift.max(it.shift);
        }
        if let Some(b) = it.last_base {
            it.last_group_after = last_group[it.area.row];
            shift = shift.max(non_negative(last_group[it.area.row] - (outer(it) - b)));
        }
        if shift > 0.0 {
            it.row.min_content = finite(it.row.min_content + shift);
            it.row.max_content = finite(it.row.max_content + shift);
            it.row.edges = finite(it.row.edges + shift);
            it.row.minimum_other = finite(it.row.minimum_other + shift);
        }
    }
}

/// An item's first baseline for the first baseline of its row lanes container: the lane it
/// starts in (`row`, after `track-reverse`), whether it takes part in its lane's first-baseline
/// sharing group, whether it has a baseline of its own, its first baseline (the bottom of its
/// border box without one) and its inline position (`x`).
#[derive(Clone, Copy)]
struct LanesBaseline {
    row: usize,
    shared: bool,
    has_baseline: bool,
    baseline: f32,
    x: f32,
}

/// The first baseline of a row lanes container in its block axis, which is its grid axis (CSS
/// Grid 3 §6.5 with CSS Grid 2 §11.6): from the items intersecting its first
/// (block-start-most) non-empty lane, in the first available of:
///
/// 1. the shared alignment baseline of the lane's first-baseline sharing group, when an item
///    there takes part in it (§9.3, already applied by [`row_lanes_baselines`]);
/// 2. an item's own first baseline, from the first of them in grid order — row-major, along
///    the inline axis from the inline start;
/// 3. the bottom of the border box of the first item in grid order, without any baseline.
///
/// An item spans multiple lanes only if it starts in the first one (a lane before it would be
/// the first non-empty one). The last baseline mirrors this walk in reverse
/// grid order using the end lane. Linear in items.
fn row_lanes_first_baseline(items: &[LanesBaseline], rtl: bool) -> Option<f32> {
    let first = items.iter().map(|i| i.row).min()?;
    // Grid order: the earliest row, then the inline start (the right one in an `rtl` grid),
    // and the order-modified document order of the items for a tie (their position in the
    // slice, which `min_by` keeps on the first).
    let order = |a: &&LanesBaseline, b: &&LanesBaseline| {
        let key = |i: &LanesBaseline| if rtl { -i.x } else { i.x };
        a.row.cmp(&b.row).then(key(a).total_cmp(&key(b)))
    };
    let first_lane = || items.iter().filter(move |i| i.row == first);
    if let Some(it) = first_lane().find(|i| i.shared) {
        return Some(it.baseline);
    }
    if let Some(it) = first_lane().filter(|i| i.has_baseline).min_by(order) {
        return Some(it.baseline);
    }
    items.iter().min_by(order).map(|i| i.baseline)
}

/// Where the `dense` packing of the item `item` at `top` (`needed` long along the stacking
/// axis, gap included) goes instead of its normal placement (CSS Grid 3 §4.4): the first
/// skipped space (a path of track openings it fits into, not the open end of a lane) whose
/// start is within the tie threshold of the lowest one and before the item's normal position,
/// or at it but earlier in the fill direction. The space must span tracks of the same total
/// used size as the item's own span. Returns the item's new start lane and position; the
/// openings of the chosen path are split and the alignment spaces of the items before and
/// after it are updated. Bounded by `work`; the search stops (and the item keeps its normal
/// placement) once the budget is spent.
#[allow(clippy::too_many_arguments)]
fn lanes_dense(
    openings: &mut [Vec<Opening>],
    running: &mut [f32],
    spaces: &mut [f32],
    sizes: &[f32],
    item: usize,
    (start_lane, span): (usize, usize),
    needed: f32,
    (top, tolerance): (f32, f32),
    auto_placed: bool,
    work: &mut usize,
) -> Option<(usize, f32)> {
    let lanes = openings.len();
    let last_start = lanes.checked_sub(span)?;
    let used = lanes_used(sizes, start_lane, span);
    let mut candidates: Vec<(usize, f32)> = Vec::new();
    let mut indices: Vec<usize> = Vec::new();
    let mut saved: Vec<(f32, f32)> = Vec::new();
    let mut lowest = f32::INFINITY;
    for start in 0..=last_start {
        if !auto_placed && start != start_lane {
            continue;
        }
        if (lanes_used(sizes, start, span) - used).abs() > 0.01 {
            continue;
        }
        let Some((pos, end)) = lanes_dense_path(
            openings,
            start,
            span,
            needed,
            &mut indices,
            &mut saved,
            work,
        ) else {
            continue;
        };
        // The open end of a lane is not a skipped space: packing there changes nothing.
        if end.is_infinite() {
            continue;
        }
        candidates.push((start, pos));
        lowest = lowest.min(pos);
    }
    if candidates.is_empty() {
        return None;
    }
    let largest = lowest + tolerance;
    let chosen = candidates.iter().position(|&(start, pos)| {
        pos <= largest && (pos < top || (pos == top && start < start_lane))
    })?;
    let (start, pos) = candidates[chosen];
    lanes_dense_path(
        openings,
        start,
        span,
        needed,
        &mut indices,
        &mut saved,
        work,
    )?;
    let dense_end = finite(pos + needed);
    for lane in (start..start + span).rev() {
        let at = lane - start;
        let idx = indices[at];
        let o = openings[lane][idx];
        let starts_before = o.start < pos;
        let ends_after = dense_end < o.end;
        if starts_before {
            // The item before the opening no longer has the part of it the dense item takes.
            if let Some(a) = o.before {
                spaces[a] = spaces[a].min(pos - o.start);
            }
            if ends_after {
                openings[lane].insert(
                    idx,
                    Opening {
                        start: o.start,
                        end: pos,
                        before: o.before,
                    },
                );
                let lower = &mut openings[lane][idx + 1];
                lower.start = dense_end;
                lower.before = Some(item);
                if !lower.end.is_infinite() {
                    spaces[item] = spaces[item].min(lower.end - lower.start);
                }
            } else {
                // Only the space before the dense item is left; it keeps its item.
                openings[lane][idx].end = pos;
            }
        } else if ends_after {
            let lower = &mut openings[lane][idx];
            lower.start = dense_end;
            lower.before = Some(item);
            if !lower.end.is_infinite() {
                spaces[item] = spaces[item].min(lower.end - lower.start);
            }
        } else {
            // The item exactly fills the opening.
            if let Some(a) = o.before {
                spaces[a] = spaces[a].min(0.0);
            }
            openings[lane].remove(idx);
        }
        if let Some(last) = openings[lane].last() {
            running[lane] = last.start;
        }
    }
    Some((start, pos))
}

/// The used total size of the `span` tracks at `start`.
fn lanes_used(sizes: &[f32], start: usize, span: usize) -> f32 {
    sizes
        .get(start..start.saturating_add(span).min(sizes.len()))
        .map_or(0.0, |s| s.iter().sum())
}

/// The alignment of an item in the inline axis, `left` and the like as `start` or `end`.
fn own_justify(item: &ComputedStyle, container: &ComputedStyle) -> AlignItems {
    let rtl = |s: &ComputedStyle| s.direction == lode_css::Direction::Rtl;
    let own = item.justify_self.unwrap_or(container.justify_items);
    own.in_direction(rtl(item), rtl(container))
}

/// `flow-start` / `flow-end` resolved against a direction: they are the start and end of the
/// placement direction, so with `reverse` (the lanes run from the inline end) the two swap.
/// Without one they act as `start` / `end`.
fn flow_relative(a: AlignItems, reverse: bool) -> AlignItems {
    match (a, reverse) {
        (AlignItems::FlowStart, false) | (AlignItems::FlowEnd, true) => AlignItems::Start,
        (AlignItems::FlowEnd, false) | (AlignItems::FlowStart, true) => AlignItems::End,
        (a, _) => a,
    }
}

/// The position of line `i` of tracks at `pos` with `size`: the outer lines are the container's
/// content edges, an inner one is in the middle of the gutter (CSS Grid 1 §9.2).
fn line_position(sizes: &[f32], pos: &[f32], i: usize) -> f32 {
    match (i.checked_sub(1).and_then(|p| pos.get(p)), pos.get(i)) {
        (Some(&p), Some(&n)) => (p + sizes[i - 1] + n) / 2.0,
        (None, Some(&n)) => n,
        (Some(&p), None) => p + sizes[i - 1],
        (None, None) => 0.0,
    }
}

/// The grid areas (left, right, top, bottom, absolute px) of the out-of-flow children.
fn grid_abs_areas(
    lines: &[[Option<usize>; 4]],
    (col_sizes, col_pos): (&[f32], &[f32]),
    (row_sizes, row_pos): (&[f32], &[f32]),
    area: FlexArea,
    rtl: bool,
) -> Vec<[Option<f32>; 4]> {
    let x = |i: Option<usize>| {
        i.map(|i| {
            let at = line_position(col_sizes, col_pos, i);
            finite(if rtl {
                area.x + area.width - at
            } else {
                area.x + at
            })
        })
    };
    let y = |i: Option<usize>| i.map(|i| finite(area.y + line_position(row_sizes, row_pos, i)));
    lines
        .iter()
        .map(|&[c0, c1, r0, r1]| {
            let (left, right) = if rtl { (c1, c0) } else { (c0, c1) };
            [x(left), x(right), y(r0), y(r1)]
        })
        .collect()
}

fn gap_is_percent(g: &Gap) -> bool {
    matches!(
        g,
        Gap::Size(LengthPercentage::Percent(_) | LengthPercentage::Calc(_))
    )
}

fn is_pct(v: LengthPercentageAuto) -> bool {
    matches!(
        v,
        LengthPercentageAuto::Percent(_) | LengthPercentageAuto::Calc(_)
    )
}

/// §6: where an item goes along one axis of its area: (offset of the margin box, start margin,
/// end margin) for `free` px left in the area. Auto margins take the free space (none when it
/// is negative); alignment is then ignored.
fn align_axis(a: AlignItems, free: f32, start: Option<f32>, end: Option<f32>) -> (f32, f32, f32) {
    let autos = usize::from(start.is_none()) + usize::from(end.is_none());
    if autos > 0 {
        let share = if free > 0.0 { free / autos as f32 } else { 0.0 };
        (0.0, start.unwrap_or(share), end.unwrap_or(share))
    } else {
        let offset = match a.with_room(free) {
            AlignItems::AnchorCenter | AlignItems::Center => free / 2.0,
            AlignItems::End | AlignItems::FlexEnd | AlignItems::FlowEnd | AlignItems::SelfEnd => {
                free
            }
            _ => 0.0,
        };
        (finite(offset), start.unwrap_or(0.0), end.unwrap_or(0.0))
    }
}

/// The used content width of an item in an area `area_w` wide (§6.2, CSS Box Alignment).
/// An intrinsic size keyword (`width: min-content`, `max-content`, `fit-content(...)`) takes
/// the item's content measure (§6.2); `width: auto` is `stretch` or, aligned by another
/// value, the smaller of its max-content width and the area (§6.2 with the area as the
/// available space, as a grid item with an auto width).
///
/// An image and the like is not stretched by the initial `normal` (see [`own_size`]).
fn used_width(it: &GItem, area_w: f32) -> f32 {
    let st = &it.node.style;
    if st.justify_self != Some(AlignItems::Stretch)
        && let Some(natural) = own_size(it.node)
    {
        return crate::replaced::used_size(st, natural, Some(area_w), None).0;
    }
    let avail = non_negative(area_w - it.ph - it.margin_sum(1, 3));
    if it.fills.0 {
        return avail;
    }
    let keywords = st.size_keywords.any().then_some(it.intr);
    let sizes = width_sizes(
        st,
        Some(area_w),
        it.ph,
        Some(avail),
        keywords,
        it.margin_sum(1, 3),
    );
    let limits = (sizes.min.unwrap_or(0.0), sizes.max.unwrap_or(MAX_COORD));
    let w = match sizes.width {
        Some(w) => w,
        None => {
            let auto_margin = it.margins[1].is_none() || it.margins[3].is_none();
            if it.justify == AlignItems::Stretch && !auto_margin {
                avail
            } else {
                it.intr.min.max(avail).min(it.intr.max)
            }
        }
    };
    clamp_size(w, limits)
}

/// The natural size of a replaced item: with `normal` alignment it keeps the size it would have
/// elsewhere (CSS Grid 2 §6.2). `normal` on the container is `stretch` in the computed style, so
/// `justify-items` and `align-items: stretch` do not stretch it either; `justify-self` and
/// `align-self` do. `None` for form controls, which are stretched like other boxes, and for an
/// image that is not there.
fn own_size(node: &BoxNode) -> Option<Option<crate::replaced::Natural>> {
    let r = node.replaced()?;
    let own = match r.control {
        None => r.image.is_some() || r.svg.is_some() || r.canvas_size.is_some(),
        Some(mark) => mark == crate::ControlMark::Frame,
    };
    own.then(|| r.natural(&node.style))
}

/// The forced content height of a grid item in an area `area_h` tall, if its block-axis
/// sizing keywords or stretch alignment decide it. `height`, `min-height` and `max-height`
/// `stretch` / `stretch()` resolve against the grid area height (CSS Box Sizing 4 §4.2).
/// An intrinsic block-axis keyword (`height: min-content`, `max-content`, `fit-content(...)`)
/// makes the height its content's block size (see [`crate::block::Geometry`]'s block-axis
/// keywords), so it is not stretched.
fn stretched_height(it: &GItem, area_h: f32) -> Option<f32> {
    let st = &it.node.style;
    let k = &st.size_keywords;
    let margins = it.margin_sum(0, 2);
    if it.fills.1 {
        return Some(non_negative(area_h - margins - it.pv));
    }
    let base = Some(area_h);
    let preferred = stretch_block_size(&k.height, base, it.pv, margins);
    let stretched = it.align == AlignItems::Stretch
        && (st.align_self == Some(AlignItems::Stretch) || own_size(it.node).is_none())
        && matches!(st.height, LengthPercentageAuto::Auto)
        && !k.height.is_intrinsic()
        && it.margins[0].is_some()
        && it.margins[2].is_some();
    if preferred.is_none() && !stretched && !k.any_height() {
        return None;
    }
    let h = preferred.unwrap_or_else(|| {
        if stretched {
            non_negative(area_h - margins - it.pv)
        } else {
            it.natural
        }
    });
    let (lo, hi) = block_limits(st, base, base, it.pv, margins);
    Some(clamp_size(h, (lo, hi)))
}

/// How the container's tracks stretch: `normal` and `stretch` stretch `auto` tracks.
fn stretches_columns(cs: &ComputedStyle) -> bool {
    matches!(
        cs.justify_content,
        JustifyContent::Normal | JustifyContent::Stretch
    )
}

fn stretches_rows(cs: &ComputedStyle) -> bool {
    cs.align_content == AlignContent::Stretch
}

/// The explicit grids of both axes of a grid container (`col_avail` / `row_avail` are the sizes
/// that auto repeats fill, when definite).
fn grid_templates<'a>(
    cs: &'a ComputedStyle,
    col_avail: Option<f32>,
    row_avail: Option<f32>,
    col_gap: f32,
    row_gap: f32,
    col_hypothetical: Option<&[f64]>,
) -> (AxisTemplate<'a>, AxisTemplate<'a>) {
    let areas = cs.grid_template_areas.as_deref();
    (
        axis_template(
            &cs.grid_template_columns,
            cs.grid_columns_extra.as_deref(),
            areas.map(|a| (a, true)),
            col_avail,
            col_gap,
            col_hypothetical,
        ),
        axis_template(
            &cs.grid_template_rows,
            cs.grid_rows_extra.as_deref(),
            areas.map(|a| (a, false)),
            row_avail,
            row_gap,
            None,
        ),
    )
}

/// What [`BlockLayout::grid_setup`] decides before the items are measured.
struct GridSetup<'b, 'c> {
    items: Vec<GItem<'b>>,
    col_sizes: Vec<f32>,
    col_pos: Vec<f32>,
    row_defs: Tracks<'c>,
    /// The column and row gaps.
    gaps: (f32, f32),
    /// The explicit lines of both axes, for the subgrid contexts of the items.
    col_lines: AxisLines,
    row_lines: AxisLines,
    /// Leading implicit tracks of the columns and rows.
    lead: (usize, usize),
    /// The empty `auto-fit` tracks that were taken out, by their index, and the repetitions of the
    /// auto repeat; both of the columns and of the rows.
    collapsed: [Vec<usize>; 2],
    repeats: [usize; 2],
    /// Whether the columns and the rows are the parent's.
    subgrid: [bool; 2],
    /// The parent's rows when this grid is a row subgrid.
    row_axis: Option<SubgridAxis>,
    /// The lines (indices into the tracks) of the container's out-of-flow children, as (column
    /// start, column end, row start, row end); `None`: the padding edge.
    abs_lines: Vec<[Option<usize>; 4]>,
    /// The work spent on the tracks so far.
    work: usize,
}

/// The row tracks of a grid.
struct GridRows {
    sizes: Vec<f32>,
    pos: Vec<f32>,
    height: f32,
}

/// The used tracks of `setup` as scripts see them: with the collapsed ones, of size 0.
#[inline(never)]
fn used_tracks(setup: &GridSetup<'_, '_>, rows: &GridRows) -> crate::GridTracks {
    let axis = |i: usize, sizes: &[f32], lead: usize| {
        (!setup.subgrid[i]).then(|| {
            let mut sizes = sizes.to_vec();
            for &at in &setup.collapsed[i] {
                sizes.insert(at.min(sizes.len()), 0.0);
            }
            crate::AxisTracks {
                sizes,
                lead,
                repeats: setup.repeats[i],
            }
        })
    };
    crate::GridTracks {
        columns: axis(0, &setup.col_sizes, setup.lead.0),
        rows: axis(1, &rows.sizes, setup.lead.1),
    }
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// Lays out the grid items `boxes` of `container` in `area` (see the module documentation).
    ///
    /// Kept small on purpose, like [`Self::layout_flex`]: only this frame, the measuring and
    /// final passes and the block layout stay on the stack while an item is laid out; the work
    /// between layouts is done by leaf functions.
    #[inline(never)]
    pub(crate) fn layout_grid<'b>(
        &self,
        container: &'b BoxNode,
        boxes: &'b [BoxNode],
        area: FlexArea,
    ) -> FlexOutput<'b> {
        let own = self.style_of(container);
        let cs = &*own;
        if cs.is_column_lanes() {
            return self.layout_lanes(container, boxes, area);
        }
        if cs.is_row_lanes() {
            return self.layout_row_lanes(container, boxes, area);
        }
        let rtl = cs.direction == lode_css::Direction::Rtl;
        let mut setup = self.grid_setup(container, boxes, &container.abs, cs, area);
        // The measuring and the final pass are out of line, each with its own locals: this frame
        // is on the stack once per nesting level.
        self.grid_measure(&mut setup, rtl);
        let rows = self.grid_rows(&mut setup, cs, area);
        self.grid_final(&mut setup, &rows, cs, area)
    }

    /// Runs the measuring layout `f` one grid measuring level deeper. The boxes and text laid
    /// out while two or more levels run are charged to the pass-wide measuring budget
    /// ([`MAX_GRID_MEASURE_WORK`]).
    #[inline(never)]
    fn charged_grid_measure<R>(&self, f: impl FnOnce() -> R) -> R {
        let depth = self.grid_measure_depth.get();
        self.grid_measure_depth.set(depth.saturating_add(1));
        let result = f();
        self.grid_measure_depth.set(depth);
        result
    }

    /// Whether the pass's measuring budget is spent and this measurement would be nested in
    /// another grid's measuring (only those are cut short; a grid that is not inside another
    /// grid's measuring always measures its items).
    fn grid_measure_spent(&self) -> bool {
        self.grid_measure_depth.get() >= 1 && self.grid_measure_work.get() == 0
    }

    /// Measures `node` at `width` with an auto height while the pass's measuring budget lasts
    /// ([`Self::measure_auto`]); once it is spent, returns the cached size if there is one and
    /// lays nothing out.
    #[inline(never)]
    fn grid_measure_auto<'b>(
        &self,
        node: &'b BoxNode,
        width: f32,
        cbw: f32,
        cb_height: Option<f32>,
    ) -> (ItemSize, Option<Box<Measured<'b>>>) {
        if self.grid_measure_spent() {
            let size = self
                .cached_item_size(node, width, cbw, cb_height)
                .unwrap_or(ItemSize {
                    height: 0.0,
                    baseline: None,
                    last_baseline: None,
                    border_bottom: 0.0,
                });
            return (size, None);
        }
        self.charged_grid_measure(|| self.measure_auto(node, width, cbw, cb_height))
    }

    /// Measures the items of `setup` in their columns (see [`Self::layout_grid`]).
    #[inline(never)]
    fn grid_measure(&self, setup: &mut GridSetup<'_, '_>, rtl: bool) {
        let env = SubgridEnv {
            col_lines: &setup.col_lines,
            row_lines: &setup.row_lines,
            lead: setup.lead,
            gaps: setup.gaps,
            rtl,
        };
        self.grid_measure_items(&mut setup.items, &setup.col_sizes, &setup.col_pos, &env);
    }

    /// The final pass of [`Self::layout_grid`]: lays the items of `setup` out in their areas,
    /// with the rows sized.
    #[inline(never)]
    fn grid_final<'b>(
        &self,
        setup: &mut GridSetup<'b, '_>,
        rows: &GridRows,
        cs: &ComputedStyle,
        area: FlexArea,
    ) -> FlexOutput<'b> {
        let rtl = cs.direction == lode_css::Direction::Rtl;
        let child_cb = ContainingBlock {
            x: area.x,
            width: area.width,
            height: area.height,
            rtl: false,
            justify_items: lode_css::AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        let mut out = FlexOutput {
            children: Vec::with_capacity(setup.items.len()),
            height: non_negative(rows.height),
            first_baseline: None,
            last_baseline: None,
            abs: Vec::new(),
            abs_areas: grid_abs_areas(
                &setup.abs_lines,
                (&setup.col_sizes, &setup.col_pos),
                (&rows.sizes, &rows.pos),
                area,
                rtl,
            ),
            tracks: Some(std::sync::Arc::new(used_tracks(setup, rows))),
        };
        let env = SubgridEnv {
            col_lines: &setup.col_lines,
            row_lines: &setup.row_lines,
            lead: setup.lead,
            gaps: setup.gaps,
            rtl,
        };
        self.grid_place_pass(
            &mut setup.items,
            &mut out,
            (&setup.col_sizes, &setup.col_pos),
            (&rows.sizes, &rows.pos),
            area,
            (child_cb, rtl),
            &env,
        );
        out
    }

    /// Lays out the items of a `grid-lanes` container in column lanes (CSS Grid 3 §4, see the
    /// module documentation): the lanes are the columns of the explicit grid, sized like grid
    /// columns; every item goes into a lane run chosen by [`lanes_place`] and stacks below it
    /// at its own height. With `grid-auto-flow: dense` an item that fits into a skipped space
    /// of the layout goes there instead ([`lanes_dense`]). Each item becomes a one-item row of
    /// its own for the final pass, so [`Self::grid_place_pass`] aligns and lays it out like a
    /// grid item; the stacking-axis alignment space of every item is its track opening below
    /// it ([`Opening`]).
    #[inline(never)]
    fn layout_lanes<'b>(
        &self,
        container: &'b BoxNode,
        boxes: &'b [BoxNode],
        area: FlexArea,
    ) -> FlexOutput<'b> {
        let own = self.style_of(container);
        let cs = &*own;
        let rtl = cs.direction == lode_css::Direction::Rtl;
        let mut setup = self.grid_setup(container, boxes, &container.abs, cs, area);
        let lanes = setup.col_sizes.len();
        let dir = cs.grid_lanes_direction;
        // The sizing saw the items placed like grid items (cycling through the lanes in order);
        // an auto item's lane is only known now. `track-reverse` runs the lanes from the inline
        // end: the sizes are reversed here, the placement below stays in logical lane order.
        if dir.track_reverse {
            setup.col_sizes.reverse();
            setup.col_pos = distributed_offsets(
                &setup.col_sizes,
                setup.gaps.0,
                distribute_of_justify(cs),
                area.width,
            );
        }
        let row_gap = setup.gaps.1;
        let tolerance = lanes_tolerance(&cs.fit_tolerance, cs, area.width);
        let dense = cs.grid_auto_flow.is_dense();
        let mut running = vec![0.0f32; lanes];
        let mut windows: Vec<f32> = Vec::new();
        let mut cursor = 0usize;
        let mut bottom = 0.0f32;
        // The items of the container's row subgrids that the row sizing looks at
        // ([`MAX_SUBGRID_ITEMS`], all of them together, like a grid parent's rows).
        let mut budget = MAX_SUBGRID_ITEMS;
        // The openings of every lane (§4.4), the alignment space of every item (§6.4), the
        // position of every item from the fill start and its outer (margin box) height, and
        // the resolved `align-items` / `align-self` of the stacking axis.
        let mut openings: Vec<Vec<Opening>> = vec![
            vec![Opening {
                start: 0.0,
                end: f32::INFINITY,
                before: None,
            }];
            lanes
        ];
        let mut spaces = vec![f32::INFINITY; setup.items.len()];
        let mut tops: Vec<(f32, f32)> = Vec::with_capacity(setup.items.len());
        let mut aligns: Vec<AlignItems> = Vec::with_capacity(setup.items.len());
        let env = SubgridEnv {
            col_lines: &setup.col_lines,
            row_lines: &setup.row_lines,
            lead: setup.lead,
            gaps: setup.gaps,
            rtl,
        };
        for (i, it) in setup.items.iter_mut().enumerate() {
            if lanes == 0 {
                break;
            }
            let span = it.area.cols.clamp(1, lanes);
            let definite = matches!(
                resolve_axis(&it.node.style.grid_column, env.col_lines),
                Axis::Definite { .. }
            );
            let normal = lanes_place(
                &running,
                span,
                definite.then_some(it.area.col),
                cursor,
                tolerance,
                &mut windows,
                &mut setup.work,
            );
            let mut start = normal;
            let mut top = running[start..start + span]
                .iter()
                .fold(0.0f32, |m, &p| m.max(p));
            // `flow-start` / `flow-end` follow the placement direction in the lanes; the
            // stacking axis resolves them with the fill direction (see `lanes_align_shift`).
            let st = &it.node.style;
            it.justify = flow_relative(own_justify(st, cs), dir.track_reverse);
            it.align = AlignItems::Start;
            it.pct_height = false;
            aligns.push(st.align_self.unwrap_or(cs.align_items));
            // The lanes in physical order, then one measure at the final lane width.
            let physical = if dir.track_reverse {
                lanes - (start + span)
            } else {
                start
            };
            it.area = Area {
                col: physical,
                cols: span,
                row: i,
                rows: 1,
            };
            self.grid_measure_item(it, &setup.col_sizes, &setup.col_pos, &env);
            // A row subgrid's own row is sized by its items, not by its whole content (which
            // overflows); §11.5 through the subgrid, like a grid parent's rows.
            if is_row_subgrid(it.node) {
                self.lanes_subgrid_row(it, (&setup.col_sizes, &setup.col_pos), &env, &mut budget);
            }
            let height = finite(non_negative(it.natural) + it.pv + it.margin_sum(0, 2));
            // `dense` backtracks into a space the layout skipped, if one matches; the
            // openings it splits already moved the running positions.
            let mut moved = false;
            if dense
                && setup.work < MAX_GRID_WORK
                && let Some((lane, pos)) = lanes_dense(
                    &mut openings,
                    &mut running,
                    &mut spaces,
                    &setup.col_sizes,
                    i,
                    (start, span),
                    finite(non_negative(height) + row_gap),
                    (top, tolerance),
                    !definite,
                    &mut setup.work,
                )
            {
                start = lane;
                top = pos;
                moved = true;
                it.area.col = if dir.track_reverse {
                    lanes - (start + span)
                } else {
                    start
                };
            }
            // A `dense` item does not move the auto-placement cursor (§4.4 rewinds it); the
            // next auto item searches from where this one's normal placement was.
            if !moved && !definite {
                cursor = normal + span;
            }
            let end = finite(top + height);
            // A normally placed item at or above its lane's running position simply moves it;
            // otherwise a new opening is left below the item above. A `dense` item already
            // split the openings of its lanes.
            for l in start..start + span {
                if moved {
                    break;
                }
                let ops = &mut openings[l];
                let last = ops.last_mut().expect("every lane has an opening");
                let cur = last.start;
                let new_running = finite(end + row_gap);
                if cur < top {
                    if let Some(a) = last.before {
                        spaces[a] = spaces[a].min(top - cur);
                    }
                    last.end = top;
                    ops.push(Opening {
                        start: new_running,
                        end: f32::INFINITY,
                        before: None,
                    });
                } else {
                    last.start = new_running;
                }
                if let Some(last) = ops.last_mut() {
                    last.before = Some(i);
                    running[l] = last.start;
                }
            }
            bottom = bottom.max(end);
            tops.push((top, height));
        }
        // The last item of every lane reaches the furthest last item of any lane in the
        // fill direction, which is the end of the block of items.
        for ops in &mut openings {
            let Some(last) = ops.last_mut() else {
                continue;
            };
            let start = finite(last.start - row_gap);
            last.start = start;
            if let Some(a) = last.before {
                spaces[a] = spaces[a].min(bottom - start);
            }
        }
        let height = match area.height {
            Some(h) => non_negative(h),
            None => bottom
                .min(area.max_height.unwrap_or(f32::INFINITY))
                .max(area.min_height),
        };
        // `align-content` moves the block of items as a whole; `fill-reverse` stacks from the
        // block end, so the default (`normal` / `stretch`) puts the block at the end.
        let d = match (cs.align_content, dir.fill_reverse) {
            (AlignContent::Stretch, true) => Distribute::End,
            (a, _) => distribute_of_align(a),
        };
        let (lead, _) = distribute_free(d, height - bottom, 1);
        // Every item is packed at its own position; an item with an alignment space in the
        // stacking axis moves through it, and `stretch` grows over it.
        let mut row_sizes = vec![0.0f32; tops.len()];
        let mut row_pos = vec![0.0f32; tops.len()];
        for (i, &(top, outer)) in tops.iter().enumerate() {
            let y = if dir.fill_reverse {
                bottom - (top + outer)
            } else {
                top
            };
            row_sizes[i] = outer;
            row_pos[i] = finite(lead + y);
        }
        let mut done = vec![false; tops.len()];
        for lane in &openings {
            for o in lane {
                let Some(a) = o.before else {
                    continue;
                };
                if std::mem::replace(&mut done[a], true) {
                    continue;
                }
                let space = spaces[a];
                let it = &setup.items[a];
                if !(space.is_finite() && space > 0.0)
                    || it.margins[0].is_none()
                    || it.margins[2].is_none()
                {
                    continue;
                }
                let (top, outer) = tops[a];
                let y = if dir.fill_reverse {
                    bottom - (top + outer)
                } else {
                    top
                };
                if aligns[a] == AlignItems::Stretch
                    && matches!(it.node.style.height, LengthPercentageAuto::Auto)
                {
                    // `stretch` grows the item over the space, toward the block start in
                    // `fill-reverse`. [`Self::grid_place_pass`] lays it out again at it.
                    row_sizes[a] = finite(outer + space);
                    row_pos[a] = finite(lead + y - if dir.fill_reverse { space } else { 0.0 });
                    setup.items[a].align = AlignItems::Stretch;
                } else {
                    // The free space is measured from the fill start, so a shift moves the
                    // item away from it: down, or up in `fill-reverse`.
                    let shift = lanes_align_shift(aligns[a], space, dir.fill_reverse);
                    let shift = if dir.fill_reverse { -shift } else { shift };
                    row_pos[a] = finite(lead + y + shift);
                }
            }
        }
        let child_cb = ContainingBlock {
            x: area.x,
            width: area.width,
            height: area.height,
            rtl: false,
            justify_items: lode_css::AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        let mut out = FlexOutput {
            children: Vec::with_capacity(setup.items.len()),
            height: non_negative(height),
            first_baseline: None,
            last_baseline: None,
            abs: Vec::new(),
            abs_areas: vec![[None; 4]; container.abs.len()],
            tracks: None,
        };
        self.grid_place_pass(
            &mut setup.items,
            &mut out,
            (&setup.col_sizes, &setup.col_pos),
            (&row_sizes, &row_pos),
            area,
            (child_cb, rtl),
            &env,
        );
        out
    }

    /// Lays out the items of a `grid-lanes` container in row lanes (CSS Grid 3 §4, see the
    /// module documentation): the lanes are the rows of the explicit grid, sized like grid rows by
    /// the items measured at their own inline size; every item goes into a lane run chosen by
    /// [`lanes_place`] (a run ties within `fit-tolerance` of the lowest position) and stacks
    /// after the items of that run in the inline axis. With `grid-auto-flow: dense` an item that
    /// fits into a skipped space of the layout goes there instead ([`lanes_dense`]).
    /// `fill-reverse` stacks them from the inline end, `justify-items` / `justify-self` move an
    /// item through the [`Opening`] after it (§6.4: the smallest over its lanes, the last one
    /// reaching the inline content end), and `align-items` / `align-self` align it in the span of
    /// lanes, `flow-start` / `flow-end` following `track-reverse`, where `stretch` grows an auto
    /// height over the rows.
    #[inline(never)]
    fn layout_row_lanes<'b>(
        &self,
        container: &'b BoxNode,
        boxes: &'b [BoxNode],
        area: FlexArea,
    ) -> FlexOutput<'b> {
        let own = self.style_of(container);
        let cs = &*own;
        let cbw = area.width;
        let rtl = cs.direction == lode_css::Direction::Rtl;
        let mut ordered: Vec<&'b BoxNode> = boxes.iter().collect();
        ordered.sort_by_key(|b| b.style.order);
        let col_gap = gap_px(&cs.column_gap, Some(cbw));
        let row_gap = gap_px(&cs.row_gap, area.height);
        let row_avail = area
            .height
            .map(non_negative)
            .or(area
                .max_height
                .map(|m| non_negative(m).max(area.min_height)))
            .or((area.min_height > 0.0).then_some(area.min_height));
        // A row subgrid takes the parent's rows as its lanes, at the parent's gap, with the
        // merged line names (CSS Grid 3 §7.2.5, §9); its own `row-gap` is ignored, and
        // without a parent grid it has no explicit rows (one implicit lane).
        let sub = self.subgrid_context(container);
        let row_axis = sub.as_ref().and_then(|s| s.rows.clone());
        let areas = cs.grid_template_areas.as_deref();
        // Each item is measured at its own inline size before the lanes are known: the stacking
        // axis has no tracks, so an auto width is its shrink-to-fit width, never the
        // container's, and that does not depend on the lanes. An auto repeat of the lanes with
        // content-sized tracks then counts from the items' content (CSS Grid 3 §3.1.1).
        let mut items: Vec<GItem<'b>> = ordered
            .iter()
            .map(|&node| {
                self.grid_prepare_item(
                    node,
                    Area {
                        col: 0,
                        cols: 1,
                        row: 0,
                        rows: 1,
                    },
                    cs,
                    cbw,
                )
            })
            .collect();
        for it in &mut items {
            // A row subgrid stretches over its lane run like a grid item, so its own tracks
            // fill it (its rows are the parent's).
            it.justify = if is_row_subgrid(it.node) {
                it.justify
            } else {
                AlignItems::Start
            };
            it.width = used_width(it, cbw);
            let (size, m) = self.grid_measure_auto(it.node, it.width, cbw, None);
            it.natural = non_negative(size.height);
            it.row = self.item_row_contribution(
                it.node,
                it.orthogonal,
                it.natural,
                it.pv,
                it.margin_sum(0, 2),
            );
            it.measured = m;
            if it.margins[0].is_some() && it.margins[2].is_some() {
                let offset = |b: Option<f32>| finite(b.unwrap_or(size.border_bottom));
                match it.align {
                    AlignItems::Baseline => it.base = Some(offset(size.baseline)),
                    AlignItems::LastBaseline => it.last_base = Some(offset(size.last_baseline)),
                    _ => {}
                }
            }
        }
        let row_hyp = row_axis.is_none().then(|| {
            hypothetical_repeat(
                cs.grid_rows_extra.as_deref(),
                items.iter().map(|it| it.row.max_content),
            )
        });
        let row_hyp = row_hyp.flatten();
        let row_t = match &row_axis {
            Some(axis) => subgrid_template(
                axis,
                cs.grid_rows_extra.as_deref(),
                areas.map(|a| (a, false)),
            ),
            None => axis_template(
                &cs.grid_template_rows,
                cs.grid_rows_extra.as_deref(),
                areas.map(|a| (a, false)),
                row_avail,
                row_gap,
                row_hyp.as_deref(),
            ),
        };
        let row_gap = row_axis.as_ref().map_or(row_gap, |a| a.gap);
        // The inline axis has no tracks: every item starts in its only implicit column. Rows are
        // the major axis of the placement, so the items cycle through the lanes in order.
        let col_lines = AxisLines::new(1);
        let styles: Vec<&ComputedStyle> = ordered.iter().map(|b| &*b.style).collect();
        let mut plan = place_items_capped(
            &styles,
            &col_lines,
            &row_t.lines,
            GridAutoFlow::Column,
            MAX_GRID_TRACKS,
        );
        let mut lanes = plan.lead_rows + row_t.tracks.len();
        for (&node, a) in ordered.iter().zip(&plan.areas) {
            if matches!(
                resolve_axis(&node.style.grid_row, &row_t.lines),
                Axis::Definite { .. }
            ) {
                lanes = lanes.max(a.row + a.rows.max(1));
            } else if row_axis.is_none() {
                // The implicit grid holds the largest span; a subgrid has no implicit rows.
                lanes = lanes.max(a.rows);
            }
        }
        let mut lanes = lanes.clamp(1, MAX_GRID_TRACKS);
        let mut row_defs = track_list(&row_t.tracks, &cs.grid_auto_rows, plan.lead_rows, lanes);
        if let Some(f) = &row_t.fit {
            collapse_tracks(
                &mut plan.areas,
                &mut row_defs,
                &mut lanes,
                plan.lead_rows,
                f,
                false,
            );
        }
        for (&a, it) in plan.areas.iter().zip(&mut items) {
            // Where an item without a definite row goes is decided below; its contribution counts
            // here, in lanes that exist.
            let rows = a.rows.clamp(1, lanes);
            it.area = Area {
                col: 0,
                cols: 1,
                row: a.row.min(lanes - rows),
                rows,
            };
        }
        let mut work = 0usize;
        let env = SubgridEnv {
            col_lines: &col_lines,
            row_lines: &row_t.lines,
            lead: (0, plan.lead_rows),
            gaps: (col_gap, row_gap),
            rtl,
        };
        let mut budget = MAX_SUBGRID_ITEMS;
        row_lanes_baselines(&mut items);
        let mut row_items = Vec::with_capacity(items.len());
        for it in &mut items {
            // A row subgrid contributes its own items to these lanes per track (§9, §11.5
            // through the subgrid) at its used inline size, instead of its whole height.
            if is_row_subgrid(it.node) {
                let inner = self.subgrid_row_items(it, it.width, None, &env, 0, &mut budget);
                row_items.extend(inner.into_iter().map(|(start, span, c)| SItem {
                    start,
                    span,
                    c,
                }));
            } else {
                row_items.push(SItem {
                    start: it.area.row,
                    span: it.area.rows,
                    c: it.row,
                });
            }
        }
        let stretch = stretches_rows(cs);
        let (row_sizes, height) = match area.height {
            Some(h) => {
                let h = non_negative(h);
                let (s, _) = size_tracks(
                    &row_defs,
                    &row_items,
                    row_gap,
                    Space::Definite(h),
                    stretch,
                    &mut work,
                );
                (s, h)
            }
            None => {
                let (s, percent) = size_tracks(
                    &row_defs,
                    &row_items,
                    row_gap,
                    Space::MaxContent,
                    stretch,
                    &mut work,
                );
                let (_, total) = offsets(&s, row_gap);
                let max = area.max_height.unwrap_or(f32::INFINITY);
                let h = total.min(max).max(area.min_height);
                if percent || h != total {
                    let (s, _) = size_tracks(
                        &row_defs,
                        &row_items,
                        row_gap,
                        Space::Definite(h),
                        stretch,
                        &mut work,
                    );
                    (s, h)
                } else {
                    (s, h)
                }
            }
        };
        let dir = cs.grid_lanes_direction;
        // `track-reverse` runs the lanes from the block end: the sizes are reversed here, the
        // placement below stays in logical lane order.
        let row_sizes = if dir.track_reverse {
            let mut reversed = row_sizes;
            reversed.reverse();
            reversed
        } else {
            row_sizes
        };
        let tolerance = lanes_tolerance(&cs.fit_tolerance, cs, height);
        let dense = cs.grid_auto_flow.is_dense();
        // `dense` compares the total used size of the lanes' tracks, which is the same in
        // either direction, so it gets the sizes in logical lane order even in `track-reverse`.
        let mut logical_sizes: Vec<f32> = Vec::new();
        if dir.track_reverse {
            logical_sizes = row_sizes.clone();
            logical_sizes.reverse();
        }
        let dense_sizes: &[f32] = if dir.track_reverse {
            &logical_sizes
        } else {
            &row_sizes
        };
        // A subgrid's rows are the parent's tracks, which `align-content` does not move: it
        // distributes only its own tracks, so they pack at the block start.
        let row_pos = match &row_axis {
            Some(_) => offsets(&row_sizes, row_gap).0,
            None => distributed_offsets(
                &row_sizes,
                row_gap,
                distribute_of_align(cs.align_content),
                height,
            ),
        };
        let mut running = vec![0.0f32; lanes];
        let mut windows: Vec<f32> = Vec::new();
        let mut cursor = 0usize;
        // The openings of every lane along the inline axis (§4.4), their end being the
        // container's inline content size; every item's alignment space in the stacking axis
        // (the smallest opening after it, §6.4), and its resolved `justify-items` /
        // `justify-self` (see the column lanes code for the same machinery mirrored).
        let mut openings: Vec<Vec<Opening>> = vec![
            vec![Opening {
                start: 0.0,
                end: f32::INFINITY,
                before: None,
            }];
            lanes
        ];
        let mut spaces = vec![f32::INFINITY; items.len()];
        let mut justifies: Vec<AlignItems> = Vec::with_capacity(items.len());
        // The stacking position and the outer (margin box) inline size of every item, from the
        // fill start.
        let mut tops: Vec<(f32, f32)> = Vec::with_capacity(items.len());
        // The first baseline of every item and its lane, for the container's own first
        // baseline (see [`row_lanes_first_baseline`]).
        let mut row_bases: Vec<LanesBaseline> = Vec::with_capacity(items.len());
        let mut last_bases = Vec::with_capacity(items.len());
        // The logical lane start of every item, for the subgrid context of its rows
        // (`track-reverse` places it at the other end of the lanes axis).
        let mut bases: Vec<usize> = Vec::with_capacity(items.len());
        let child_cb = ContainingBlock {
            x: area.x,
            width: cbw,
            height: area.height,
            rtl: false,
            justify_items: lode_css::AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        let mut out = FlexOutput {
            children: Vec::with_capacity(items.len()),
            height: non_negative(height),
            first_baseline: None,
            last_baseline: None,
            abs: Vec::new(),
            abs_areas: vec![[None; 4]; container.abs.len()],
            tracks: None,
        };
        for (i, it) in items.iter_mut().enumerate() {
            if lanes == 0 {
                break;
            }
            let span = it.area.rows.clamp(1, lanes);
            let definite = matches!(
                resolve_axis(&it.node.style.grid_row, &row_t.lines),
                Axis::Definite { .. }
            );
            let normal = lanes_place(
                &running,
                span,
                definite.then_some(it.area.row),
                cursor,
                tolerance,
                &mut windows,
                &mut work,
            );
            let mut start = normal;
            let mut top = running[start..start + span]
                .iter()
                .fold(0.0f32, |m, &p| m.max(p));
            let outer = finite(non_negative(it.width) + it.ph + it.margin_sum(1, 3));
            // The lanes are the block axis, so `flow-start` / `flow-end` follow the
            // placement direction (`track-reverse` runs them from the block end); the
            // stacking axis resolves them with the fill direction below.
            let st = &it.node.style;
            it.align = flow_relative(st.align_self.unwrap_or(cs.align_items), dir.track_reverse);
            it.justify = AlignItems::Start;
            justifies.push(own_justify(st, cs));
            // `dense` backtracks into a space the layout skipped, if one matches; the
            // openings it splits already moved the running positions.
            let mut moved = false;
            if dense
                && work < MAX_GRID_WORK
                && let Some((lane, pos)) = lanes_dense(
                    &mut openings,
                    &mut running,
                    &mut spaces,
                    dense_sizes,
                    i,
                    (start, span),
                    finite(outer + col_gap),
                    (top, tolerance),
                    !definite,
                    &mut work,
                )
            {
                start = lane;
                top = pos;
                moved = true;
            }
            // A `dense` item does not move the auto-placement cursor (§4.4 rewinds it); the
            // next auto item searches from where this one's normal placement was.
            if !moved && !definite {
                cursor = normal + span;
            }
            bases.push(start);
            let end = finite(top + outer);
            // A normally placed item at or after its lane's running position simply moves the
            // lane along; otherwise it leaves a new opening behind it (the space between the
            // previous item and this one, the gap of this item excluded). A `dense` item
            // already split the openings of its lanes.
            for l in start..start + span {
                if moved {
                    break;
                }
                let ops = &mut openings[l];
                let last = ops.last_mut().expect("every lane has an opening");
                let cur = last.start;
                let new_running = finite(end + col_gap);
                if cur < top {
                    if let Some(a) = last.before {
                        spaces[a] = spaces[a].min(top - cur);
                    }
                    last.end = top;
                    ops.push(Opening {
                        start: new_running,
                        end: f32::INFINITY,
                        before: None,
                    });
                } else {
                    last.start = new_running;
                }
                if let Some(last) = ops.last_mut() {
                    last.before = Some(i);
                    running[l] = last.start;
                }
            }
            it.area.row = if dir.track_reverse {
                lanes - (start + span)
            } else {
                start
            };
            it.area.rows = span;
            tops.push((top, outer));
        }
        // Explicit packing aligns the stack as a single subject, including
        // interior gaps but excluding the last gap. Leave the entire opening
        // for item alignment with normal packing.
        let (reach, lead) = match cs.justify_content {
            JustifyContent::Normal | JustifyContent::Stretch => (cbw, 0.0),
            _ => {
                let used = tops
                    .iter()
                    .fold(0.0f32, |end, &(pos, size)| end.max(finite(pos + size)));
                let free = finite(cbw - used);
                let (offset, _) = distribute_free(distribute_of_justify(cs), free, 1);
                (
                    used,
                    if dir.fill_reverse {
                        free - offset
                    } else {
                        offset
                    },
                )
            }
        };
        for ops in &mut openings {
            let Some(last) = ops.last_mut() else {
                continue;
            };
            let start = finite(last.start - col_gap);
            last.start = start;
            if let Some(a) = last.before {
                spaces[a] = spaces[a].min(reach - start);
            }
        }
        // Each item is placed at its own stacking position, `justify-items` / `justify-self`
        // moving it through the free space after it; `align-items` / `align-self` align it in
        // the span of lanes and `stretch` grows it over their height.
        for (i, it) in items.iter_mut().enumerate() {
            let (top, outer) = tops[i];
            let span = it.area.rows.max(1);
            // The alignment space is the smallest opening after the item over its lanes
            // (§6.4); `stretch` and `baseline` stay at the start of the fill direction
            // (`stretch` is not supported in the stacking axis).
            let space = spaces[i];
            let d = if space.is_finite() && space > 0.0 {
                finite(top + lanes_align_shift(justifies[i], space, dir.fill_reverse))
            } else {
                top
            };
            let d = finite(d + lead);
            // The item's distance `d` is measured from the fill start: the inline start,
            // else the inline end with `fill-reverse`; `rtl` mirrors the inline axis too.
            let x = if rtl != dir.fill_reverse {
                finite(area.x + area.width - (d + outer))
            } else {
                finite(area.x + d)
            };
            let (ry, ah) = extent(&row_sizes, &row_pos, it.area.row, span);
            // A subgrid item needs its parent's tracks to be laid out again, so it keeps its
            // measured size (subgrids are not supported in row lanes yet).
            let sub = it
                .node
                .style
                .grid_rows_extra
                .as_deref()
                .is_some_and(|e| e.subgrid)
                || it
                    .node
                    .style
                    .grid_columns_extra
                    .as_deref()
                    .is_some_and(|e| e.subgrid);
            let forced = (!sub).then(|| stretched_height(it, ah)).flatten();
            let content_h = forced.unwrap_or(it.natural);
            let (mut oy, mt, mb) = align_axis(
                it.align,
                ah - (content_h + it.pv + it.margin_sum(0, 2)),
                it.margins[0],
                it.margins[2],
            );
            if it.base.is_some() {
                oy = it.shift;
            } else if let Some(b) = it.last_base {
                let row_h = row_sizes.get(it.area.row).copied().unwrap_or_default();
                oy = finite(row_h - it.last_group_after - b);
            }
            let margin = crate::EdgeSizes {
                top: mt,
                right: it.margins[1].unwrap_or(0.0),
                bottom: mb,
                left: it.margins[3].unwrap_or(0.0),
            };
            let y = finite(area.y + ry + oy);
            // A row subgrid takes the parent's rows as its lanes, which its own layout needs
            // now that they are sized: it is laid out again with them.
            let ctx = self.lanes_subgrid_context(
                it,
                bases[i],
                if dir.track_reverse {
                    &logical_sizes
                } else {
                    &row_sizes
                },
                row_gap,
                &row_t.lines,
                plan.lead_rows,
                rtl,
                dir.track_reverse,
            );
            let subgrid = ctx.is_some();
            let mut m =
                self.with_subgrid(ctx, || self.grid_final_item(it, forced, cbw, None, subgrid));
            let old = m.layout.dimensions.margin;
            let (dx, dy) = (x + margin.left - old.left, y + margin.top - old.top);
            translate(&mut m.layout, dx, dy);
            for a in &mut m.abs {
                a.shift(dx, dy);
            }
            m.layout.dimensions.margin = margin;
            // The item's first baseline, else the bottom of its border box, for the
            // container's own first baseline (§11.6 in the grid axis).
            let baseline = m.baseline.map_or_else(
                || {
                    let bb = m.layout.dimensions.border_box();
                    finite(bb.y + bb.height)
                },
                |b| finite(b + dy),
            );
            row_bases.push(LanesBaseline {
                row: it.area.row,
                shared: it.base.is_some(),
                has_baseline: m.baseline.is_some(),
                baseline,
                x,
            });
            last_bases.push(LanesBaseline {
                row: usize::MAX.saturating_sub(it.area.row.saturating_add(span)),
                shared: it.last_base.is_some(),
                has_baseline: m.last_baseline.is_some(),
                baseline: m.last_baseline.map_or_else(
                    || {
                        let bb = m.layout.dimensions.border_box();
                        finite(bb.y + bb.height)
                    },
                    |b| finite(b + dy),
                ),
                x,
            });
            out.abs.append(&mut m.abs);
            let mut layout: LayoutBox = m.layout;
            apply_relative(&mut layout, child_cb);
            out.children.push(layout);
        }
        // The container's first baseline in its block axis, which is its grid axis (§6.5, CSS
        // Grid 2 §11.6): from the items intersecting its first non-empty lane.
        out.first_baseline = row_lanes_first_baseline(&row_bases, rtl);
        last_bases.reverse();
        out.last_baseline = row_lanes_first_baseline(&last_bases, !rtl);
        out
    }

    /// The placement, the items and the column sizes of a grid (everything before the items are
    /// measured). Out of line, and boxed, so that its many temporaries stay off the frame of
    /// [`Self::layout_grid`], which is on the stack once per nesting level.
    #[inline(never)]
    fn grid_setup<'b, 'c>(
        &self,
        container: &'b BoxNode,
        boxes: &'b [BoxNode],
        abs: &[AbsChild],
        cs: &'c ComputedStyle,
        area: FlexArea,
    ) -> Box<GridSetup<'b, 'c>> {
        let cbw = area.width;
        let mut ordered: Vec<&'b BoxNode> = boxes.iter().collect();
        ordered.sort_by_key(|b| b.style.order);
        let sub = self.subgrid_context(container);
        let sub_columns = sub.as_ref().is_some_and(|s| s.columns.is_some());
        // A subgrid takes the parent's gap on its subgridded axis; its own is ignored.
        let col_gap = sub
            .as_ref()
            .and_then(|s| s.columns.as_ref())
            .map_or_else(|| gap_px(&cs.column_gap, Some(cbw)), |a| a.gap);
        let row_gap = sub
            .as_ref()
            .and_then(|s| s.rows.as_ref())
            .map_or_else(|| gap_px(&cs.row_gap, area.height), |a| a.gap);
        // The size an auto repeat of the rows fills: the height, else the max height (floored
        // by the min height), else a definite min height.
        let row_avail = area
            .height
            .map(non_negative)
            .or(area
                .max_height
                .map(|m| non_negative(m).max(area.min_height)))
            .or((area.min_height > 0.0).then_some(area.min_height));
        // An auto repeat of the columns with content-sized tracks counts from the items'
        // content (CSS Grid 3 §3.1.1), which their max-content contributions give without
        // laying them out.
        let col_hyp = hypothetical_repeat(cs.grid_columns_extra.as_deref(), {
            ordered.iter().map(|b| {
                let st = &b.style;
                let m = resolve_margin(&st.margin.right, cbw).unwrap_or(0.0)
                    + resolve_margin(&st.margin.left, cbw).unwrap_or(0.0);
                column_contribution(
                    self.scrolls_content(b),
                    st,
                    self.content_intrinsic(b),
                    horizontal_edges(st, cbw),
                    m,
                )
                .max_content
            })
        });
        let (mut col_t, mut row_t) = grid_templates(
            cs,
            Some(cbw),
            row_avail,
            col_gap,
            row_gap,
            col_hyp.as_deref(),
        );
        let areas = cs.grid_template_areas.as_deref();
        if let Some(axis) = sub.as_ref().and_then(|s| s.columns.as_ref()) {
            col_t = subgrid_template(
                axis,
                cs.grid_columns_extra.as_deref(),
                areas.map(|a| (a, true)),
            );
        }
        if let Some(axis) = sub.as_ref().and_then(|s| s.rows.as_ref()) {
            row_t = subgrid_template(
                axis,
                cs.grid_rows_extra.as_deref(),
                areas.map(|a| (a, false)),
            );
        }
        let (plan, [col_defs, row_defs], collapsed) = {
            let styles: Vec<&ComputedStyle> = ordered.iter().map(|b| &*b.style).collect();
            self.grid_plan(cs, &styles, &col_t, &row_t)
        };
        let mut work = 0usize;
        // An `auto-fit` collapse renumbers the lines: those grids keep the padding box.
        let abs_lines = abs
            .iter()
            .map(|a| {
                if col_t.fit.is_some() || row_t.fit.is_some() {
                    return [None; 4];
                }
                let line = |b: Option<i64>, lead: usize, count: usize| {
                    let at = usize::try_from(b? + lead as i64).ok()?;
                    (at <= count).then_some(at)
                };
                let (cs0, cs1) = abs_lines(&a.node.style.grid_column, &col_t.lines);
                let (rs0, rs1) = abs_lines(&a.node.style.grid_row, &row_t.lines);
                let (lc, lr) = (plan.lead_columns, plan.lead_rows);
                [
                    line(cs0, lc, plan.columns),
                    line(cs1, lc, plan.columns),
                    line(rs0, lr, plan.rows),
                    line(rs1, lr, plan.rows),
                ]
            })
            .collect();

        let items = self.grid_prepare_items(&ordered, &plan, cs, cbw);
        let env = SubgridEnv {
            col_lines: &col_t.lines,
            row_lines: &row_t.lines,
            lead: (plan.lead_columns, plan.lead_rows),
            gaps: (col_gap, row_gap),
            rtl: cs.direction == lode_css::Direction::Rtl,
        };
        let col_items = self.grid_column_items(&items, &env, cbw);
        let (col_sizes, _) = size_tracks(
            &col_defs,
            &col_items,
            col_gap,
            Space::Definite(cbw),
            stretches_columns(cs),
            &mut work,
        );
        let col_pos = distributed_offsets(
            &col_sizes,
            col_gap,
            if sub_columns {
                Distribute::Start
            } else {
                distribute_of_justify(cs)
            },
            cbw,
        );
        Box::new(GridSetup {
            items,
            col_sizes,
            col_pos,
            row_defs,
            gaps: (col_gap, row_gap),
            col_lines: col_t.lines,
            row_lines: row_t.lines,
            lead: (plan.lead_columns, plan.lead_rows),
            collapsed,
            repeats: [col_t.repeats, row_t.repeats],
            subgrid: [sub_columns, sub.as_ref().is_some_and(|s| s.rows.is_some())],
            row_axis: sub.and_then(|s| s.rows),
            abs_lines,
            work,
        })
    }

    /// The row sizes and offsets and the height of a grid whose items are measured. No layout.
    #[inline(never)]
    fn grid_rows(
        &self,
        setup: &mut GridSetup<'_, '_>,
        cs: &ComputedStyle,
        area: FlexArea,
    ) -> GridRows {
        // A row subgrid has exactly the parent's rows across its span, at the parent's gap.
        if let Some(axis) = setup.row_axis.take() {
            let sizes = axis.sizes;
            let (pos, total) = offsets(&sizes, axis.gap);
            let height = match area.height {
                Some(h) => non_negative(h),
                None => total
                    .min(area.max_height.unwrap_or(f32::INFINITY))
                    .max(area.min_height),
            };
            return GridRows { sizes, pos, height };
        }
        // A percentage row gap in an auto-height grid counts 0 while the rows are sized and then
        // resolves against the resulting content height (Grid 1 §11.1, Box Alignment 3 §8.1).
        let deferred_gap = area.height.is_none() && gap_is_percent(&cs.row_gap);
        let mut row_gap = if deferred_gap { 0.0 } else { setup.gaps.1 };
        let row_defs = &setup.row_defs;
        let work = &mut setup.work;
        // A row subgrid's own items contribute to these rows per track (§9), so they are
        // looked at instead of the subgrid's whole intrinsic height.
        let env = SubgridEnv {
            col_lines: &setup.col_lines,
            row_lines: &setup.row_lines,
            lead: setup.lead,
            gaps: setup.gaps,
            rtl: cs.direction == lode_css::Direction::Rtl,
        };
        let row_items = self.grid_row_items(&setup.items, (&setup.col_sizes, &setup.col_pos), &env);
        let stretch_rows = stretches_rows(cs);
        let (sizes, height) = match area.height {
            Some(h) => {
                let h = non_negative(h);
                let (s, _) = size_tracks(
                    row_defs,
                    &row_items,
                    row_gap,
                    Space::Definite(h),
                    stretch_rows,
                    work,
                );
                (s, h)
            }
            None => {
                let (s, percent) = size_tracks(
                    row_defs,
                    &row_items,
                    row_gap,
                    Space::MaxContent,
                    stretch_rows,
                    work,
                );
                let (_, total) = offsets(&s, row_gap);
                let max = area.max_height.unwrap_or(f32::INFINITY);
                let h = total.min(max).max(area.min_height);
                if percent || h != total {
                    let (s, _) = size_tracks(
                        row_defs,
                        &row_items,
                        row_gap,
                        Space::Definite(h),
                        stretch_rows,
                        work,
                    );
                    (s, h)
                } else {
                    (s, h)
                }
            }
        };
        if deferred_gap {
            row_gap = gap_px(&cs.row_gap, Some(height));
        }
        let pos = distributed_offsets(
            &sizes,
            row_gap,
            distribute_of_align(cs.align_content),
            height,
        );
        GridRows { sizes, pos, height }
    }

    /// Places the items, charging the tracks to the pass's budget ([`MAX_GRID_TRACK_BUDGET`]),
    /// and returns the placement with the track sizes of both axes (empty `auto-fit` repeats
    /// collapsed).
    #[inline(never)]
    fn grid_plan<'c>(
        &self,
        cs: &ComputedStyle,
        styles: &[&ComputedStyle],
        col_t: &AxisTemplate<'c>,
        row_t: &AxisTemplate<'c>,
    ) -> (Placement, [Tracks<'c>; 2], [Vec<usize>; 2]) {
        let budget = self.grid_track_budget.get();
        let cap = if budget == 0 {
            FALLBACK_TRACKS
        } else {
            MAX_GRID_TRACKS
        };
        let mut plan =
            place_items_capped(styles, &col_t.lines, &row_t.lines, cs.grid_auto_flow, cap);
        self.grid_track_budget
            .set(budget.saturating_sub(plan.columns + plan.rows));
        let mut col_defs = track_list(
            &col_t.tracks,
            &cs.grid_auto_columns,
            plan.lead_columns,
            plan.columns,
        );
        let mut row_defs = track_list(&row_t.tracks, &cs.grid_auto_rows, plan.lead_rows, plan.rows);
        let mut collapsed = [Vec::new(), Vec::new()];
        if let Some(f) = &col_t.fit {
            collapsed[0] = collapse_tracks(
                &mut plan.areas,
                &mut col_defs,
                &mut plan.columns,
                plan.lead_columns,
                f,
                true,
            );
        }
        if let Some(f) = &row_t.fit {
            collapsed[1] = collapse_tracks(
                &mut plan.areas,
                &mut row_defs,
                &mut plan.rows,
                plan.lead_rows,
                f,
                false,
            );
        }
        (plan, [col_defs, row_defs], collapsed)
    }

    /// Resolves every item's margins, edges and column contributions. No layout.
    #[inline(never)]
    fn grid_prepare_items<'b>(
        &self,
        ordered: &[&'b BoxNode],
        plan: &Placement,
        cs: &ComputedStyle,
        cbw: f32,
    ) -> Vec<GItem<'b>> {
        ordered
            .iter()
            .zip(&plan.areas)
            .map(|(&node, &area)| self.grid_prepare_item(node, area, cs, cbw))
            .collect()
    }

    #[inline(never)]
    fn grid_prepare_item<'b>(
        &self,
        node: &'b BoxNode,
        area: Area,
        cs: &ComputedStyle,
        cbw: f32,
    ) -> GItem<'b> {
        let st = &node.style;
        let of_grid = matches!(cs.display, Display::Grid | Display::InlineGrid);
        let fills = (
            of_grid && is_column_subgrid(node),
            of_grid && is_row_subgrid(node),
        );
        let margin =
            |m: &LengthPercentageAuto, fills: bool| resolve_margin(m, cbw).or(fills.then_some(0.0));
        let margins = [
            margin(&st.margin.top, fills.1),
            margin(&st.margin.right, fills.0),
            margin(&st.margin.bottom, fills.1),
            margin(&st.margin.left, fills.0),
        ];
        let ph = horizontal_edges(st, cbw);
        let pv = vertical_edges(st, cbw);
        let side = |lp: &LengthPercentage, border: f32| resolve_lp(lp, cbw) + non_negative(border);
        let ph_l = side(&st.padding.left, st.border_width.left);
        let ph_r = side(&st.padding.right, st.border_width.right);
        let pv_t = side(&st.padding.top, st.border_width.top);
        let pv_b = side(&st.padding.bottom, st.border_width.bottom);
        let intr = self.content_intrinsic(node);
        let m = margins[1].unwrap_or(0.0) + margins[3].unwrap_or(0.0);
        GItem {
            node,
            area,
            margins,
            ph,
            pv,
            ph_l,
            ph_r,
            pv_t,
            pv_b,
            intr,
            col: column_contribution(self.scrolls_content(node), st, intr, ph, m),
            row: Contrib::default(),
            justify: match fills.0 {
                true => AlignItems::Stretch,
                false => flow_relative(own_justify(st, cs), false),
            },
            align: match fills.1 {
                true => AlignItems::Stretch,
                false => flow_relative(st.align_self.unwrap_or(cs.align_items), false),
            },
            fills,
            width: 0.0,
            pct_height: is_pct(st.height.clone())
                || is_pct(st.min_height.clone())
                || is_pct(st.max_height.clone())
                || st.size_keywords.any_height(),
            base: None,
            shift: 0.0,
            last_base: None,
            last_group_after: 0.0,
            natural: 0.0,
            orthogonal: cs.writing_mode != st.writing_mode,
            measured: None,
        }
    }

    /// The subgrid context the parent grid supplied for `container`, if any.
    fn subgrid_context(&self, container: &BoxNode) -> Option<SubgridContext> {
        let node = std::ptr::from_ref(container) as usize;
        self.subgrid
            .borrow()
            .iter()
            .rev()
            .find(|c| c.node == node)
            .cloned()
    }

    /// The subgrid axes of the item `it` from the parent's used tracks, if it is a subgrid item.
    /// `row_sizes` is `None` while the parent's rows are not sized yet (the measuring pass).
    fn item_subgrid_context(
        &self,
        it: &GItem<'_>,
        col_sizes: &[f32],
        row_sizes: Option<&[f32]>,
        env: &SubgridEnv<'_>,
    ) -> Option<SubgridContext> {
        let st = &it.node.style;
        // A `grid-lanes` container only takes the parent's rows: its columns are its own.
        let lanes = st.is_column_lanes() || st.is_row_lanes();
        if !lanes && !matches!(st.display, Display::Grid | Display::InlineGrid) {
            return None;
        }
        let child_rtl = st.direction == lode_css::Direction::Rtl;
        let columns = if lanes {
            None
        } else {
            st.grid_columns_extra
                .as_deref()
                .filter(|e| e.subgrid)
                .map(|_| {
                    let (edges, flip) = subgrid_edges(it, true, child_rtl, env.rtl);
                    subgrid_axis(
                        col_sizes,
                        it.area.col,
                        it.area.cols,
                        env.gaps.0,
                        env.col_lines,
                        env.lead.0,
                        edges,
                        flip,
                    )
                })
        };
        let rows = row_sizes
            .filter(|_| st.grid_rows_extra.as_deref().is_some_and(|e| e.subgrid))
            .map(|rows| {
                let (edges, _) = subgrid_edges(it, false, child_rtl, env.rtl);
                subgrid_axis(
                    rows,
                    it.area.row,
                    it.area.rows,
                    env.gaps.1,
                    env.row_lines,
                    env.lead.1,
                    edges,
                    false,
                )
            });
        if columns.is_none() && rows.is_none() {
            return None;
        }
        Some(SubgridContext {
            node: std::ptr::from_ref(it.node) as usize,
            columns,
            rows,
        })
    }

    /// The subgrid context of the item `it` of a row lanes container whose logical lane is
    /// `start`: its rows are the parent's lanes across its span, at the parent's gap, with the
    /// merged line names (CSS Grid 3 §7.2.5, §9). `sizes` is the parent's lanes in its own
    /// (logical) order; `track_reverse` runs them from the block end, so the subgrid's rows
    /// run the other way in its own block direction.
    #[allow(clippy::too_many_arguments)]
    fn lanes_subgrid_context(
        &self,
        it: &GItem<'_>,
        start: usize,
        sizes: &[f32],
        gap: f32,
        lines: &AxisLines,
        lead: usize,
        rtl: bool,
        track_reverse: bool,
    ) -> Option<SubgridContext> {
        let st = &it.node.style;
        st.grid_rows_extra.as_deref().filter(|e| e.subgrid)?;
        let child_rtl = st.direction == lode_css::Direction::Rtl;
        let (edges, _) = subgrid_edges(it, false, child_rtl, rtl);
        let rows = subgrid_axis(
            sizes,
            start,
            it.area.rows,
            gap,
            lines,
            lead,
            edges,
            track_reverse,
        );
        Some(SubgridContext {
            node: std::ptr::from_ref(it.node) as usize,
            columns: None,
            rows: Some(rows),
        })
    }

    /// Runs `f` with the subgrid context `ctx` visible to the layout of the item's box.
    fn with_subgrid<R>(&self, ctx: Option<SubgridContext>, f: impl FnOnce() -> R) -> R {
        let Some(ctx) = ctx else { return f() };
        self.subgrid.borrow_mut().push(ctx);
        let out = f();
        self.subgrid.borrow_mut().pop();
        out
    }

    /// The items the parent's column sizing sees: a column subgrid contributes its own items
    /// per track (§9), every other item its whole column contribution.
    #[inline(never)]
    fn grid_column_items(&self, items: &[GItem<'_>], env: &SubgridEnv<'_>, cbw: f32) -> Vec<SItem> {
        let mut out = Vec::with_capacity(items.len());
        let mut budget = MAX_SUBGRID_ITEMS;
        for it in items {
            if is_column_subgrid(it.node) {
                let inner = self.subgrid_column_items(it, env, cbw, 0, &mut budget);
                out.extend(
                    inner
                        .into_iter()
                        .map(|(start, span, c)| SItem { start, span, c }),
                );
            } else {
                out.push(SItem {
                    start: it.area.col,
                    span: it.area.cols.max(1),
                    c: it.col,
                });
            }
        }
        out
    }

    /// §9: the items of the column subgrid `it` contribute to the parent's columns per track
    /// (§11.5 through the subgrid) instead of as one whole intrinsic size. Returns (start,
    /// span, contribution) in the parent's tracks, including the subgrid's own inline-start
    /// and inline-end edges on the first and last track they sit on. `depth` bounds nested
    /// subgrids and `budget` the items looked at.
    #[inline(never)]
    fn subgrid_column_items(
        &self,
        it: &GItem<'_>,
        env: &SubgridEnv<'_>,
        cbw: f32,
        depth: usize,
        budget: &mut usize,
    ) -> Vec<(usize, usize, Contrib)> {
        let st = &it.node.style;
        let base = it.area.col;
        let span = it.area.cols;
        if span == 0 || depth >= MAX_SUBGRID_DEPTH {
            return Vec::new();
        }
        let child_rtl = st.direction == lode_css::Direction::Rtl;
        let ((start_edge, end_edge), flip) = subgrid_edges(it, true, child_rtl, env.rtl);
        // The subgrid's explicit grid on its own axis: the parent's tracks and names across
        // its span, and its own line names. Its sizes only matter for their count.
        let col_axis = SubgridAxis {
            sizes: vec![0.0; span],
            gap: env.gaps.0,
            names: subgrid_names(span, base, env.lead.0, env.col_lines, flip),
        };
        let areas = st.grid_template_areas.as_deref();
        let col_t = subgrid_template(
            &col_axis,
            st.grid_columns_extra.as_deref(),
            areas.map(|a| (a, true)),
        );
        let row_t = match st.grid_rows_extra.as_deref().filter(|e| e.subgrid) {
            Some(extra) => {
                let rows = SubgridAxis {
                    sizes: vec![0.0; it.area.rows],
                    gap: env.gaps.1,
                    names: subgrid_names(
                        it.area.rows,
                        it.area.row,
                        env.lead.1,
                        env.row_lines,
                        false,
                    ),
                };
                subgrid_template(&rows, Some(extra), areas.map(|a| (a, false)))
            }
            None => axis_template(
                &st.grid_template_rows,
                st.grid_rows_extra.as_deref(),
                st.grid_template_areas.as_deref().map(|a| (a, false)),
                None,
                0.0,
                None,
            ),
        };
        let children = match &it.node.content {
            BoxContent::Blocks(boxes) => boxes,
            BoxContent::Inline(_) => return Vec::new(),
        };
        let mut ordered: Vec<&BoxNode> = children.iter().collect();
        ordered.sort_by_key(|b| b.style.order);
        let styles: Vec<&ComputedStyle> = ordered.iter().map(|b| &*b.style).collect();
        let plan = place_items_capped(
            &styles,
            &col_t.lines,
            &row_t.lines,
            st.grid_auto_flow,
            MAX_GRID_TRACKS,
        );
        let lead = plan.lead_columns;
        let inner_env = SubgridEnv {
            col_lines: &col_t.lines,
            row_lines: &row_t.lines,
            lead: (plan.lead_columns, plan.lead_rows),
            gaps: env.gaps,
            rtl: child_rtl,
        };
        // A track of the subgrid's implicit grid as one of the parent's; `None` outside the
        // parent's span (the subgrid's own implicit tracks have no parent track).
        let map = |s: usize, n: usize| -> Option<(usize, usize)> {
            let s = s.checked_sub(lead)?;
            if s >= span {
                return None;
            }
            let end = (s + n.max(1)).min(span);
            Some(if flip {
                (base + span - end, end - s)
            } else {
                (base + s, end - s)
            })
        };
        let mut out = Vec::new();
        for (node, &area) in ordered.iter().zip(&plan.areas) {
            if *budget == 0 {
                break;
            }
            *budget = budget.saturating_sub(1);
            let child = self.grid_prepare_item(node, area, st, cbw);
            let inner = if is_column_subgrid(node) {
                self.subgrid_column_items(&child, &inner_env, cbw, depth + 1, budget)
            } else {
                vec![(area.col, area.cols.max(1), child.col)]
            };
            for (s, n, c) in inner {
                let Some((at, len)) = map(s, n) else { continue };
                // The subgrid's own edges sit on its first and last track.
                let mut edge = 0.0;
                if s == lead {
                    edge += start_edge;
                }
                if s + n >= lead + span {
                    edge += end_edge;
                }
                let c = if edge > 0.0 {
                    shift_contrib(c, edge)
                } else {
                    c
                };
                out.push((at, len, c));
            }
        }
        // The subgrid's own edges, even where no item starts or ends.
        let first = if flip { base + span - 1 } else { base };
        let last = if flip { base } else { base + span - 1 };
        if first == last {
            let e = start_edge + end_edge;
            if e > 0.0 {
                out.push((first, 1, edge_contrib(e)));
            }
        } else {
            if start_edge > 0.0 {
                out.push((first, 1, edge_contrib(start_edge)));
            }
            if end_edge > 0.0 {
                out.push((last, 1, edge_contrib(end_edge)));
            }
        }
        out
    }

    /// The items the parent's row sizing sees: a row subgrid contributes its own items per
    /// track (§9), every other item its whole row contribution.
    #[inline(never)]
    fn grid_row_items(
        &self,
        items: &[GItem<'_>],
        (col_sizes, col_pos): (&[f32], &[f32]),
        env: &SubgridEnv<'_>,
    ) -> Vec<SItem> {
        let mut out = Vec::with_capacity(items.len());
        let mut budget = MAX_SUBGRID_ITEMS;
        for it in items {
            if is_row_subgrid(it.node) {
                let (_, area_w) = extent(col_sizes, col_pos, it.area.col, it.area.cols);
                let content_w = non_negative(area_w - it.ph);
                let inner = self.subgrid_row_items(
                    it,
                    content_w,
                    Some((col_sizes, col_pos)),
                    env,
                    0,
                    &mut budget,
                );
                out.extend(
                    inner
                        .into_iter()
                        .map(|(start, span, c)| SItem { start, span, c }),
                );
            } else {
                out.push(SItem {
                    start: it.area.row,
                    span: it.area.rows.max(1),
                    c: it.row,
                });
            }
        }
        out
    }

    /// §11.5 through the subgrid for a row subgrid `it` of a column lanes container: its
    /// items contribute to the lanes' stacking rows per track, so the item's row (the
    /// subgrid's own track) is only as tall as the content of that track. Sets
    /// `it.natural` to the subgrid's content height over its subgridded rows; its whole
    /// content (an item in an implicit row) overflows instead of growing them.
    #[inline(never)]
    fn lanes_subgrid_row(
        &self,
        it: &mut GItem<'_>,
        (col_sizes, col_pos): (&[f32], &[f32]),
        env: &SubgridEnv<'_>,
        budget: &mut usize,
    ) {
        let (_, area_w) = extent(col_sizes, col_pos, it.area.col, it.area.cols);
        let content_w = non_negative(area_w - it.ph);
        let inner =
            self.subgrid_row_items(it, content_w, Some((col_sizes, col_pos)), env, 0, budget);
        let base = it.area.row;
        let span = it.area.rows.max(1);
        let items: Vec<SItem> = inner
            .into_iter()
            .filter_map(|(start, n, c)| {
                let start = start.checked_sub(base)?;
                (start < span).then(|| SItem {
                    start,
                    span: n.min(span - start).max(1),
                    c,
                })
            })
            .collect();
        // The lanes' stacking row is `auto` (the items are stacked, not placed into tracks).
        let mut work = 0usize;
        let (sizes, _) = size_tracks(
            &vec![TrackSize::AUTO; span],
            &items,
            env.gaps.1,
            Space::MaxContent,
            false,
            &mut work,
        );
        let total = sizes.iter().sum::<f32>() + env.gaps.1 * span.saturating_sub(1) as f32;
        it.natural = non_negative(finite(total) - it.pv - it.margin_sum(0, 2));
    }

    /// §9: the items of the row subgrid `it` contribute to the parent's rows per track
    /// (§11.5 through the subgrid) instead of as one whole intrinsic height. Returns (start,
    /// span, contribution) in the parent's rows, including the subgrid's own block-start and
    /// block-end edges on the first and last row they sit on. The subgrid's own columns are
    /// sized so its items are measured at their used widths: `content_w` is the subgrid's
    /// content width, and `cols` the parent's sized columns when the parent is a grid (the
    /// subgrid's own columns then take them if they are a subgrid too; a row lanes parent
    /// has no columns to take). `depth` bounds nested row subgrids and `budget` the items
    /// looked at.
    #[inline(never)]
    fn subgrid_row_items(
        &self,
        it: &GItem<'_>,
        content_w: f32,
        cols: Option<(&[f32], &[f32])>,
        env: &SubgridEnv<'_>,
        depth: usize,
        budget: &mut usize,
    ) -> Vec<(usize, usize, Contrib)> {
        let st = &it.node.style;
        let base = it.area.row;
        let span = it.area.rows;
        if span == 0 || depth >= MAX_SUBGRID_DEPTH {
            return Vec::new();
        }
        let child_rtl = st.direction == lode_css::Direction::Rtl;
        let ((start_edge, end_edge), _) = subgrid_edges(it, false, child_rtl, env.rtl);
        // The subgrid's own rows are the parent's rows across its span, so its items are
        // placed in its own line numbering and mapped back below.
        let row_axis = SubgridAxis {
            sizes: vec![0.0; span],
            gap: env.gaps.1,
            names: subgrid_names(span, base, env.lead.1, env.row_lines, false),
        };
        let areas = st.grid_template_areas.as_deref();
        let row_t = subgrid_template(
            &row_axis,
            st.grid_rows_extra.as_deref(),
            areas.map(|a| (a, false)),
        );
        // The subgrid's items are measured at their used widths, so its columns are sized
        // against its content width exactly as the parent sizes them.
        let sub_ctx =
            cols.and_then(|(sizes, pos)| self.item_subgrid_context(it, sizes, Some(pos), env));
        let col_axis = sub_ctx.as_ref().and_then(|c| c.columns.as_ref());
        let col_gap = col_axis.map_or_else(|| gap_px(&st.column_gap, Some(content_w)), |a| a.gap);
        let col_t = match col_axis {
            Some(axis) => subgrid_template(
                axis,
                st.grid_columns_extra.as_deref(),
                areas.map(|a| (a, true)),
            ),
            None => axis_template(
                &st.grid_template_columns,
                st.grid_columns_extra.as_deref(),
                areas.map(|a| (a, true)),
                Some(content_w),
                col_gap,
                None,
            ),
        };
        let children = match &it.node.content {
            BoxContent::Blocks(boxes) => boxes,
            BoxContent::Inline(_) => return Vec::new(),
        };
        let mut ordered: Vec<&BoxNode> = children.iter().collect();
        ordered.sort_by_key(|b| b.style.order);
        let styles: Vec<&ComputedStyle> = ordered.iter().map(|b| &*b.style).collect();
        let mut plan = place_items_capped(
            &styles,
            &col_t.lines,
            &row_t.lines,
            st.grid_auto_flow,
            MAX_GRID_TRACKS,
        );
        let mut col_defs = track_list(
            &col_t.tracks,
            &st.grid_auto_columns,
            plan.lead_columns,
            plan.columns,
        );
        let mut row_defs = track_list(&row_t.tracks, &st.grid_auto_rows, plan.lead_rows, plan.rows);
        if let Some(f) = &col_t.fit {
            collapse_tracks(
                &mut plan.areas,
                &mut col_defs,
                &mut plan.columns,
                plan.lead_columns,
                f,
                true,
            );
        }
        if let Some(f) = &row_t.fit {
            collapse_tracks(
                &mut plan.areas,
                &mut row_defs,
                &mut plan.rows,
                plan.lead_rows,
                f,
                false,
            );
        }
        let mut items: Vec<GItem<'_>> = ordered
            .iter()
            .zip(&plan.areas)
            .map(|(&node, &area)| self.grid_prepare_item(node, area, st, content_w))
            .collect();
        let inner_env = SubgridEnv {
            col_lines: &col_t.lines,
            row_lines: &row_t.lines,
            lead: (plan.lead_columns, plan.lead_rows),
            gaps: env.gaps,
            rtl: child_rtl,
        };
        let mut work = 0usize;
        let col_items = self.grid_column_items(&items, &inner_env, content_w);
        let (cols, _) = size_tracks(
            &col_defs,
            &col_items,
            col_gap,
            Space::Definite(content_w),
            stretches_columns(st),
            &mut work,
        );
        let col_pos = offsets(&cols, col_gap).0;
        // §11.5 through the subgrid: every item is measured at its used width, which is what
        // its block contribution needs.
        let lead = plan.lead_rows;
        let mut inner = Vec::with_capacity(items.len());
        for item in &mut items {
            if *budget == 0 {
                break;
            }
            *budget = budget.saturating_sub(1);
            let (_, item_w) = extent(&cols, &col_pos, item.area.col, item.area.cols);
            item.width = used_width(item, item_w);
            let c = if is_row_subgrid(item.node) {
                let (_, item_w) = extent(&cols, &col_pos, item.area.col, item.area.cols);
                let content_w = non_negative(item_w - item.ph);
                self.subgrid_row_items(
                    item,
                    content_w,
                    Some((&cols, &col_pos)),
                    &inner_env,
                    depth + 1,
                    budget,
                )
            } else {
                // An item that is itself a column subgrid takes the subgrid's columns, as it
                // would when the subgrid is laid out.
                let ctx = self.item_subgrid_context(item, &cols, None, &inner_env);
                let (size, _) = self.with_subgrid(ctx, || {
                    self.grid_measure_auto(item.node, item.width, item_w, None)
                });
                let natural = non_negative(size.height);
                let c = self.item_row_contribution(
                    item.node,
                    item.orthogonal,
                    natural,
                    item.pv,
                    item.margin_sum(0, 2),
                );
                vec![(item.area.row, item.area.rows.max(1), c)]
            };
            inner.extend(c);
        }
        // A track of the subgrid's implicit grid as one of the parent's; `None` outside the
        // parent's span (the subgrid's own implicit tracks have no parent track).
        let map = |s: usize, n: usize| -> Option<(usize, usize)> {
            let s = s.checked_sub(lead)?;
            if s >= span {
                return None;
            }
            let end = (s + n.max(1)).min(span);
            Some((base + s, end - s))
        };
        let mut out = Vec::with_capacity(inner.len() + 2);
        for (s, n, c) in inner {
            let Some((at, len)) = map(s, n) else { continue };
            // The subgrid's own edges sit on its first and last row.
            let mut edge = 0.0;
            if s == lead {
                edge += start_edge;
            }
            if s + n >= lead + span {
                edge += end_edge;
            }
            let c = if edge > 0.0 {
                shift_contrib(c, edge)
            } else {
                c
            };
            out.push((at, len, c));
        }
        // The subgrid's own edges, even where no item starts or ends.
        if span == 1 {
            let e = start_edge + end_edge;
            if e > 0.0 {
                out.push((base, 1, edge_contrib(e)));
            }
        } else {
            if start_edge > 0.0 {
                out.push((base, 1, edge_contrib(start_edge)));
            }
            if end_edge > 0.0 {
                out.push((base + span - 1, 1, edge_contrib(end_edge)));
            }
        }
        out
    }

    /// The row contribution of the item `node`. An orthogonal item whose writing mode is
    /// vertical has its inline axis along the grid's rows (the container is horizontal): its
    /// content heights are the transposed box's intrinsic inline sizes, not the height of a
    /// horizontal layout.
    fn item_row_contribution(
        &self,
        node: &BoxNode,
        orthogonal: bool,
        natural: f32,
        pv: f32,
        margins: f32,
    ) -> Contrib {
        let st = &node.style;
        if orthogonal
            && self.vertical_item_eligible(node)
            && let Some(intr) = self.vertical_inline_intrinsic(node)
        {
            return row_contribution_sizes(
                self.scrolls_content(node),
                st,
                non_negative(intr.min),
                non_negative(intr.max),
                pv,
                margins,
            );
        }
        row_contribution(self.scrolls_content(node), st, natural, pv, margins)
    }

    /// Lays one item out at its used width (auto height) and records its row contributions.
    #[inline(never)]
    fn grid_measure_item(
        &self,
        it: &mut GItem<'_>,
        col_sizes: &[f32],
        col_pos: &[f32],
        env: &SubgridEnv<'_>,
    ) {
        let (_, area_w) = extent(col_sizes, col_pos, it.area.col, it.area.cols);
        it.width = used_width(it, area_w);
        // The parent's columns are sized, so a column subgrid can already take them.
        let ctx = self.item_subgrid_context(it, col_sizes, None, env);
        let (size, m) = self.with_subgrid(ctx, || {
            self.grid_measure_auto(it.node, it.width, area_w, None)
        });
        let natural = non_negative(size.height);
        it.natural = natural;
        it.row =
            self.item_row_contribution(it.node, it.orthogonal, natural, it.pv, it.margin_sum(0, 2));
        // Baseline sharing (Box Alignment 3 §9.3): an item with `align-self: baseline` or
        // `last baseline` and no auto block margins joins the group of its start row. Without
        // a baseline of its own it uses the bottom of its border box (as flex items do).
        if it.margins[0].is_some() && it.margins[2].is_some() {
            match it.align {
                AlignItems::Baseline => {
                    it.base = Some(
                        size.baseline
                            .map_or_else(|| finite(size.border_bottom), finite),
                    );
                }
                AlignItems::LastBaseline => {
                    it.last_base = Some(
                        size.last_baseline
                            .map_or_else(|| finite(size.border_bottom), finite),
                    );
                }
                _ => {}
            }
        }
        it.measured = m;
    }

    /// Lays every item out at its used width (auto height) and records its row contributions.
    #[inline(never)]
    fn grid_measure_items(
        &self,
        items: &mut [GItem<'_>],
        col_sizes: &[f32],
        col_pos: &[f32],
        env: &SubgridEnv<'_>,
    ) {
        for it in items.iter_mut() {
            self.grid_measure_item(it, col_sizes, col_pos, env);
        }
        row_lanes_baselines(items);
    }

    /// §6: aligns every item in its area, lays it out a final time and appends it.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn grid_place_pass<'b>(
        &self,
        items: &mut [GItem<'b>],
        out: &mut FlexOutput<'b>,
        (col_sizes, col_pos): (&[f32], &[f32]),
        (row_sizes, row_pos): (&[f32], &[f32]),
        area: FlexArea,
        (child_cb, rtl): (ContainingBlock, bool),
        env: &SubgridEnv<'_>,
    ) {
        let mut first: Option<((usize, usize), f32)> = None;
        let mut last: Option<((usize, usize), f32)> = None;
        // A horizontal grid item has no natural baseline in the inline
        // direction. Synthesize one at its border end. First groups share
        // the greatest distance from start, last groups the greatest end
        // margin. Automatic margins take precedence over self alignment.
        let mut inline_bases = vec![(f32::NEG_INFINITY, f32::NEG_INFINITY); col_sizes.len()];
        for it in items.iter() {
            if let (Some((first, last)), Some(left), Some(right)) = (
                inline_bases.get_mut(it.area.col),
                it.margins[3],
                it.margins[1],
            ) {
                let (start, end) = if rtl { (right, left) } else { (left, right) };
                match it.justify {
                    AlignItems::Baseline => *first = first.max(start + it.width + it.ph),
                    AlignItems::LastBaseline => *last = last.max(end),
                    _ => {}
                }
            }
        }
        for it in items.iter_mut() {
            let (cx, aw) = extent(col_sizes, col_pos, it.area.col, it.area.cols);
            let (ry, ah) = extent(row_sizes, row_pos, it.area.row, it.area.rows);
            if (it.pct_height || it.node.style.size_keywords.any_height())
                && it.node.style.justify_self != Some(AlignItems::Stretch)
                && let Some(natural) = own_size(it.node)
            {
                // The height of the area decides the width of a picture through its ratio.
                let st = &it.node.style;
                it.width = crate::replaced::used_size(st, natural, Some(aw), Some(ah)).0;
            }
            // Columns are laid out from the inline-start edge; in an `rtl` grid that is the
            // right one, so the item's start margin is its right margin and its place is
            // mirrored below.
            let (m_start, m_end) = if rtl {
                (it.margins[1], it.margins[3])
            } else {
                (it.margins[3], it.margins[1])
            };
            let (mut ox, ms, me) = align_axis(
                it.justify,
                aw - (it.width + it.ph + it.margin_sum(1, 3)),
                m_start,
                m_end,
            );
            if let Some(&(first, last)) = inline_bases.get(it.area.col)
                && m_start.is_some()
                && m_end.is_some()
            {
                let baseline = ms + it.width + it.ph;
                ox = match it.justify {
                    AlignItems::Baseline => finite(first - baseline),
                    AlignItems::LastBaseline => finite(aw - last - baseline),
                    _ => ox,
                };
            }
            let (ml, mr) = if rtl { (me, ms) } else { (ms, me) };
            let forced = stretched_height(it, ah);
            // A row subgrid needs the parent's rows, which are only known now; a column subgrid
            // already had them while it was measured.
            let ctx = self.item_subgrid_context(it, col_sizes, Some(row_sizes), env);
            let row_subgrid = it
                .node
                .style
                .grid_rows_extra
                .as_deref()
                .is_some_and(|e| e.subgrid);
            let mut m = self.with_subgrid(ctx, || {
                self.grid_final_item(it, forced, aw, Some(ah), row_subgrid)
            });
            // The measured height did not have the rows, which a percentage and a row subgrid need.
            let content_h = forced.unwrap_or(if it.pct_height || row_subgrid {
                m.layout.dimensions.content.height
            } else {
                it.natural
            });
            let (mut oy, mt, mb) = align_axis(
                it.align,
                ah - (content_h + it.pv + it.margin_sum(0, 2)),
                it.margins[0],
                it.margins[2],
            );
            if it.base.is_some() {
                oy = it.shift;
            } else if let Some(b) = it.last_base {
                // Last-baseline group of the start row: anchored at the row's block end.
                let row_h = row_sizes.get(it.area.row).copied().unwrap_or(0.0);
                oy = finite(row_h - it.last_group_after - b);
            }
            let margin = crate::EdgeSizes {
                top: mt,
                right: mr,
                bottom: mb,
                left: ml,
            };
            let x = if rtl {
                let outer = it.width + it.ph + ml + mr;
                finite(area.x + area.width - (cx + ox + outer))
            } else {
                finite(area.x + cx + ox)
            };
            let y = finite(area.y + ry + oy);
            let old = m.layout.dimensions.margin;
            let (dx, dy) = (x + margin.left - old.left, y + margin.top - old.top);
            translate(&mut m.layout, dx, dy);
            for a in &mut m.abs {
                a.shift(dx, dy);
            }
            m.layout.dimensions.margin = margin;
            let key = (it.area.row, it.area.col);
            if first.is_none_or(|(k, _)| key < k) {
                let baseline = match m.baseline {
                    Some(b) => finite(b + dy),
                    None => {
                        let bb = m.layout.dimensions.border_box();
                        finite(bb.y + bb.height)
                    }
                };
                first = Some((key, baseline));
            }
            if last.is_none_or(|(k, _)| key > k) {
                let baseline = match m.last_baseline {
                    Some(b) => finite(b + dy),
                    None => {
                        let bb = m.layout.dimensions.border_box();
                        finite(bb.y + bb.height)
                    }
                };
                last = Some((key, baseline));
            }
            out.abs.append(&mut m.abs);
            let mut layout: LayoutBox = m.layout;
            apply_relative(&mut layout, child_cb);
            out.children.push(layout);
        }
        out.first_baseline = first.map(|(_, b)| b);
        out.last_baseline = last.map(|(_, b)| b);
    }

    /// The item's final layout: the measured one unless its height is forced to something else
    /// or it needs its area's height for percentages (see [`crate::flex::MAX_FLEX_RELAYOUTS`]).
    /// `area_h` is the item's area height; a row lanes container passes `None`, so an item's
    /// percentage height stays auto there. The decision uses the measured height, so an item
    /// whose measured layout was not kept (see [`BlockLayout::measure_auto`]) is laid out once,
    /// not first at an auto height again.
    #[inline(never)]
    fn grid_final_item<'b>(
        &self,
        it: &mut GItem<'b>,
        forced: Option<f32>,
        area_w: f32,
        area_h: Option<f32>,
        rerun: bool,
    ) -> Box<Measured<'b>> {
        let height_differs = forced.is_some_and(|h| (it.natural - h).abs() > 0.01);
        let pct = it.pct_height && area_h.is_some();
        let relayout = height_differs && (it.measured.is_none() || !self.ignores_height(it.node));
        if relayout || pct || rerun {
            let budget = self.flex_budget.get();
            let work = self.grid_relayout_work.get();
            if budget > 0 && work > 0 && !self.grid_measure_spent() {
                self.flex_budget.set(budget - 1);
                let cb_height = area_h.filter(|_| it.pct_height);
                let before = self.block_layouts.get();
                let m = self.charged_grid_measure(|| {
                    self.measure_item(it.node, it.width, forced, area_w, cb_height)
                });
                let spent = self.block_layouts.get().saturating_sub(before);
                self.grid_relayout_work.set(work.saturating_sub(spent));
                return m;
            }
        }
        let mut m = match it.measured.take() {
            Some(m) => m,
            None => self
                .charged_grid_measure(|| self.measure_item(it.node, it.width, None, area_w, None)),
        };
        if let (true, Some(h)) = (height_differs, forced) {
            m.layout.dimensions.content.height = non_negative(h);
        }
        m
    }

    /// Min-/max-content widths of the content box of a grid container: its columns sized under
    /// a min-content and a max-content constraint (§11.1 with an indefinite container).
    #[inline(never)]
    pub(crate) fn grid_intrinsic(&self, b: &BoxNode, children: &[BoxNode]) -> Intrinsic {
        let own = self.style_of(b);
        let cs = &*own;
        let mut ordered: Vec<&BoxNode> = children.iter().collect();
        ordered.sort_by_key(|c| c.style.order);
        let styles: Vec<&ComputedStyle> = ordered.iter().map(|c| &*c.style).collect();
        // A percentage column gap cannot be resolved here and counts 0; auto repeats count 1.
        let gap = gap_px(&cs.column_gap, Some(0.0));
        let (col_t, row_t) = grid_templates(cs, None, None, gap, 0.0, None);
        // A row lanes container is as wide as its widest lane run: the items at their
        // max-content widths go into the run with the lowest position, in order (definite
        // `grid-row` starts are honoured; sizing ignores `fit-tolerance` and does not cycle the
        // items through the lanes as placement does, a documented deviation).
        if cs.is_row_lanes() {
            // A row subgrid's lanes are its parent's rows, which the intrinsic sizing does
            // not have: its items are in separate lanes, so its inline size is the largest
            // of their contributions (a documented deviation: items of one lane of a row
            // subgrid do not add up).
            if cs.grid_rows_extra.as_deref().is_some_and(|e| e.subgrid) {
                let mut min = 0.0f32;
                let mut max = 0.0f32;
                for node in &ordered {
                    let st = &node.style;
                    let ph = horizontal_edges(st, 0.0);
                    let m = resolve_margin(&st.margin.left, 0.0).unwrap_or(0.0)
                        + resolve_margin(&st.margin.right, 0.0).unwrap_or(0.0);
                    let intr = self.content_intrinsic(node);
                    let c = column_contribution(self.scrolls_content(b), st, intr, ph, m);
                    min = min.max(c.min_content);
                    max = max.max(c.max_content);
                }
                return Intrinsic::new(non_negative(min), non_negative(max).max(non_negative(min)));
            }
            let lanes = row_t.tracks.len().max(1);
            let mut running = vec![0.0f32; lanes];
            let mut windows: Vec<f32> = Vec::new();
            let mut work = 0usize;
            let mut cursor = 0usize;
            let mut max = 0.0f32;
            for node in &ordered {
                let st = &node.style;
                let ph = horizontal_edges(st, 0.0);
                let m = resolve_margin(&st.margin.left, 0.0).unwrap_or(0.0)
                    + resolve_margin(&st.margin.right, 0.0).unwrap_or(0.0);
                let intr = self.content_intrinsic(node);
                let outer =
                    column_contribution(self.scrolls_content(b), st, intr, ph, m).max_content;
                let (span, definite) = match resolve_axis(&st.grid_row, &row_t.lines) {
                    Axis::Definite { start, span } => (span, Some(start.max(0) as usize)),
                    Axis::Auto { span } => (span, None),
                };
                let span = span.clamp(1, lanes);
                let start = lanes_place(
                    &running,
                    span,
                    definite,
                    cursor,
                    0.0,
                    &mut windows,
                    &mut work,
                );
                let top = running[start..start + span]
                    .iter()
                    .fold(0.0f32, |m, &p| m.max(p));
                for r in running.iter_mut().skip(start).take(span) {
                    *r = finite(top + outer);
                }
                if definite.is_none() {
                    cursor = start + span;
                }
                max = max.max(top + outer);
            }
            return Intrinsic::new(max, max);
        }
        let (plan, [defs, _], _) = self.grid_plan(cs, &styles, &col_t, &row_t);
        let items: Vec<SItem> = ordered
            .iter()
            .zip(&plan.areas)
            .map(|(c, a)| {
                let st = &c.style;
                let ph = horizontal_edges(st, 0.0);
                let m = resolve_margin(&st.margin.left, 0.0).unwrap_or(0.0)
                    + resolve_margin(&st.margin.right, 0.0).unwrap_or(0.0);
                let intr = self.content_intrinsic(c);
                SItem {
                    start: a.col,
                    span: a.cols.max(1),
                    c: column_contribution(self.scrolls_content(b), st, intr, ph, m),
                }
            })
            .collect();
        let mut work = 0usize;
        let mut total = |space| {
            let (sizes, _) = size_tracks(&defs, &items, gap, space, false, &mut work);
            offsets(&sizes, gap).1
        };
        let min = total(Space::MinContent);
        let max = total(Space::MaxContent);
        Intrinsic {
            min: non_negative(min),
            max: non_negative(max).max(non_negative(min)),
        }
    }
}
