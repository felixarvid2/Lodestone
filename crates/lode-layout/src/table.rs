//! Tables (CSS 2.1 §17): the automatic table layout algorithm for widths (§17.5.2.2), row heights
//! (§17.5.3), `border-spacing` (§17.6.1), collapsed borders (§17.6.2) and captions.
//!
//! Box generation ([`crate::box_gen`]) has already fixed the box tree up (anonymous table
//! objects, captions first, header group first, footer group last), so a table's content is
//! `[captions..., row groups...]`, a row group's rows, a row's cells; for `border-collapse:
//! collapse` it has also resolved the borders (see [`crate::table_grid`]). Layout then works in
//! these steps:
//!
//! 1. The cells are placed in the slot grid of the HTML table processing model
//!    ([`grid_of`]): `colspan` and `rowspan`, overlapping cells and the row group boundary for
//!    `rowspan` included.
//! 2. Each column's minimum and maximum width is the largest of the cells that span only it
//!    (content min / max plus padding and border); a cell with a definite `width` has that (at
//!    least its min) as its maximum, and its column counts as fixed. Cells that span several
//!    columns are then taken in order of increasing `colspan`: if the cell's minimum (maximum)
//!    is more than the columns it spans (and the spacing between them) already provide, the
//!    missing width is added to the spanned columns' minimum (maximum) widths in proportion to
//!    their maximum widths (equally when those are all 0), to the auto columns only unless all
//!    spanned columns are fixed.
//! 3. The table's used width (see [`BlockLayout::table_width`]) is the specified `width` (never
//!    less than the minimum), or shrink-to-fit (`min(max(min, available), max)`) when `auto`.
//!    The table is no narrower than the min-content width of its captions, which do not widen it
//!    further.
//! 4. [`distribute`] gives the columns their widths: at most the table's width minus the spacing
//!    shares between the columns' minimum and maximum widths in proportion to `max - min`; more
//!    width than the maxima goes to the non-fixed columns (all columns when there are none) in
//!    proportion to their maximum width; less than the minima leaves every column at its minimum
//!    and the table overflows.
//! 5. Cells are laid out as block formatting context roots ([`Flow::Cell`]) at the width of the
//!    columns they span. A row is as tall as its tallest single-row cell (or its `height`, or a
//!    cell's `height`, which are minimums); baseline-aligned cells (`vertical-align: baseline`
//!    and every value other than `top`, `middle` and `bottom`) share a baseline, and the row is
//!    as tall as the largest height above plus the largest below it (§17.5.3). A cell that spans
//!    rows then adds what it is taller than the rows it spans (plus the spacing between them)
//!    to those rows in proportion to their heights (equally when all are 0), taking the cells in
//!    order of increasing `rowspan`.
//! 6. A table `height` is a minimum: any extra height is shared among the rows in proportion to
//!    their heights. The cells are stretched to the rows they span and their content is aligned
//!    (`top`, `middle`, `bottom`, `baseline`).
//!
//! Cells are laid out once, at the position the rows have when they are reached, and moved to
//! their final row tops afterwards (`translate`), so nested tables are laid out only once however
//! the rows grow. Only a cell with percentage heights in it is laid out again when it or the table
//! has a height (CSS Tables 3 §3.11), within the budget of flex items (see
//! [`BlockLayout::relay_cells`]). A cell that spans rows is a child of the last row it spans, so that it paints
//! over the backgrounds of the rows above.
//!
//! Percentage widths (a cell's `width: N%` in a column it alone spans, or a `<col>` /
//! `<colgroup>` `width`) make a column take at least N% of the column space (the table's width
//! minus the spacing): the column's width is `max(N% of the space, its minimum)` and the other
//! columns share the rest as before. Percentages over 100% in total are cut at 100%, in column
//! order. The table's maximum content width is raised so that every percentage column gets its
//! share of its maximum (`max / N%`, and the other columns' maxima over the unclaimed share), so
//! a shrink-to-fit table is wide enough. A percentage `width` on a cell that spans several
//! columns is treated as `auto`, and `calc()` mixing px and % in a column or cell `width` too.
//! A `<col>` `width` in px acts like a definite `width` on the cells of the column (the column's
//! maximum is the larger of it and the column's minimum); the `width` of a `<colgroup>` applies
//! to its columns only when it has no `<col>` children.
//!
//! `table-layout: fixed` (§17.5.2.1) applies when the table's `width` is not `auto` (otherwise
//! the automatic algorithm runs). The columns' widths then come only from the `<col>` elements
//! (`width` px or %) and the cells of the first row (a cell's `width` plus its padding and
//! border, shared equally over the columns it spans; the cell contents are never measured);
//! columns left without a width share what remains of the table's width equally, or, when every
//! column has one, the extra width is spread over them in proportion to their widths. The
//! table is as wide as the larger of its `width` and the columns' sum. Cell content wider than
//! its column overflows. The table's intrinsic widths are that sum (or the table's px `width`),
//! captions not included.
//!
//! The layers of a table paint from bottom to top as in CSS 2.1 §17.5.1: the table, column
//! groups, columns, row groups, rows, cells. A column's and a column group's background is
//! painted as boxes covering the cells of the column (the gaps between rows and columns, and
//! slots without a cell, show what is below); row and row group backgrounds fill their boxes,
//! which include the `border-spacing` between their columns. In the separated model the
//! borders and padding of rows and row groups do not apply (§17.6.1, §17.5): they take no space
//! and paint nothing. In the collapsing model the borders of rows, row groups, columns and column
//! groups take part in the conflict resolution ([`crate::table_grid`]).
//!
//! The wrapper and its grid share a layout node. The wrapper participates in flow and
//! contains the captions. Only the inner table receives the background, padding and borders.
//! Deviations documented in `docs/ENGINE_ROADMAP.md`:
//! a row group without rows generates no box; a baseline-aligned cell that spans several rows
//! is aligned to the top.
//!
//! `visibility: collapse` (CSS 2.1 §17.5.5) on a row, row group, column or column group (never
//! on a table that itself computes to `collapse`, which only hides it) removes the track after
//! sizing: the columns and rows get the sizes they would have had, then a collapsed track
//! becomes 0 wide / tall and takes no `border-spacing` either, so the table loses the track and
//! one spacing (`TableOut::narrow` makes the table box itself narrower). A collapsed group
//! collapses its rows / columns whatever their own `visibility`. A cell all of whose rows or
//! columns are collapsed is not generated (even with `visibility: visible`). A cell that spans
//! some collapsed tracks is laid out at the uncollapsed size, starts where its first track now
//! is and is clipped (`overflow: hidden` on that axis) to the remaining tracks. Column and
//! column group backgrounds of collapsed columns are not painted. In the collapsing borders model
//! the resolved border lines are not re-resolved: the segments inside a collapsed row or column
//! are not painted, the lines on both sides of it end up on top of each other, and the
//! neighbouring cells keep the half borders they were given. The table's intrinsic widths
//! (shrink-to-fit parents) still count the collapsed columns, and an auto-margin table is
//! centred as if it were not narrowed.
//!
//! Caps (docs/SECURITY_MODEL.md): see [`crate::table_grid`]; the boxes painting column and column
//! group backgrounds are limited to [`MAX_COLUMN_BACKGROUND_BOXES`] per table. Column metrics are computed once per
//! table (cached by box address), so nested tables are measured once however deeply they nest.

use std::rc::Rc;

use lode_css::{
    BorderCollapse, BorderStyle, BoxSizing, CaptionSide, Color, ComputedStyle, Display, Edges,
    EmptyCells, LengthPercentage, LengthPercentageAuto, Overflow, Position, SharedStyle,
    SizeKeyword, TableLayout, VerticalAlign, Visibility,
};

use crate::block::{
    BlockLayout, BlockResult, CollapsedMargin, ContainingBlock, Flow, PendingAbs, apply_relative,
    clamp_size, content_size, horizontal_edges, lp_to_lpa, resolve_lp, resolve_margin, size_limits,
};
use crate::box_gen::{BoxContent, BoxExtra, BoxNode};
use crate::intrinsic::Intrinsic;
use crate::table_grid::{
    CellRef, ColDef, CollapsedBorders, Grid, Line, RowRef, SizeSpec, grid_of, half_after,
    half_before,
};
use crate::text_system::{TextSystem, finite, non_negative};
use crate::{BoxKind, Children, Dimensions, EdgeSizes, LayoutBox, Rect, translate};

#[cfg(test)]
pub(crate) use crate::table_grid::{MAX_TABLE_COLUMNS, MAX_TABLE_ROWS};

/// Most boxes painting the backgrounds of columns and column groups in one table; further runs
/// of cells are not painted (each box carries a copy of the background style).
pub(crate) const MAX_COLUMN_BACKGROUND_BOXES: usize = 10_000;

impl LayoutBox {
    /// The table grid's box within its wrapper, in document coordinates.
    /// The wrapper holds the caption margins and is used by normal flow and
    /// hit testing. Derive the grid without introducing a second node ID.
    pub fn table_grid_dimensions(&self, wrapper: Dimensions) -> Dimensions {
        if !self.style.display.is_table() {
            return wrapper;
        }
        let mut d = wrapper;
        let outer = wrapper.border_box();
        let mut start = outer.y;
        let mut end = outer.y + outer.height;
        for caption in &self.children {
            if caption.style.display != Display::TableCaption {
                continue;
            }
            let cap = caption.dimensions.margin_box();
            let y = wrapper.content.y + cap.y;
            match caption.style.caption_side {
                CaptionSide::Top => start = start.max(y + cap.height),
                CaptionSide::Bottom => end = end.min(y),
            }
        }
        let offset = finite(start - outer.y);
        d.content.y = finite(d.content.y + offset);
        d.content.height = non_negative(finite(
            d.content.height - offset - (outer.y + outer.height - end),
        ));
        d
    }
}

/// Where a table's content box is.
#[derive(Copy, Clone, Debug)]
pub(crate) struct TableArea {
    /// Distances from the grid's content edges to the wrapper edges, excluding captions.
    pub outer: Edges<f32>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    /// The used `height` (a minimum), if definite.
    pub height: Option<f32>,
}

pub(crate) struct TableOut<'b> {
    pub children: Vec<LayoutBox>,
    /// Height of the content box (captions and grid).
    pub height: f32,
    pub abs: Vec<PendingAbs<'b>>,
    /// The baseline of the first row (CSS 2.1 §17.5.3).
    pub first_baseline: Option<f32>,
    /// That of the last row (CSS Box Alignment 3 §9.1).
    pub last_baseline: Option<f32>,
    /// How much narrower than the area the table is because of collapsed columns.
    pub narrow: f32,
}

/// Width bounds of one column.
#[derive(Copy, Clone, Debug, Default)]
struct Column {
    min: f32,
    max: f32,
    /// Some cell or the `<col>` has a definite `width` (px).
    fixed: bool,
    /// The column's percentage `width`, already cut so that all together are at most 100.
    pct: Option<f32>,
    /// Fixed layout: the padding and border of the first-row cell whose percentage `width` gave
    /// `pct`, added to the percentage's share (the `width` is the content width).
    pct_extra: f32,
}

/// The measured columns of a table (cached per table).
#[derive(Debug)]
pub(crate) struct TableMetrics {
    columns: Vec<Column>,
    /// `table-layout: fixed` applies: the columns are widths to keep, not bounds.
    fixed_layout: bool,
    /// Min-/max-content widths of the table's content box: the columns plus spacing, or the
    /// widest caption.
    pub intrinsic: Intrinsic,
}

/// `border-spacing` of table `style`: none in the collapsing borders model (§17.6.2).
fn spacing_of(style: &ComputedStyle) -> (f32, f32) {
    if style.border_collapse == BorderCollapse::Collapse {
        (0.0, 0.0)
    } else {
        style.border_spacing
    }
}

/// Column widths for `avail` px of column space (the table's width without the spacing).
fn distribute(m: &TableMetrics, avail: f32) -> Vec<f32> {
    if m.fixed_layout {
        distribute_fixed(&m.columns, avail)
    } else {
        distribute_auto(&m.columns, avail)
    }
}

/// `table-layout: fixed` (§17.5.2.1, CSS Tables 3 §3.9.3.2): columns with a width keep it, and
/// percentage columns get their share of `avail`, all of them less when they do not fit in what
/// those leave. The rest goes to the columns with neither, equally; without any to those with a
/// width, else to the percentage columns, in proportion to their widths (equally if all are 0).
fn distribute_fixed(columns: &[Column], avail: f32) -> Vec<f32> {
    let share = |c: &Column, p: f32| finite(p / 100.0 * avail + c.pct_extra);
    let sum = |of: &dyn Fn(&Column) -> f32| finite(columns.iter().map(of).sum());
    let given = sum(&|c| if c.fixed { c.max } else { 0.0 });
    let shares = sum(&|c| c.pct.map_or(0.0, |p| share(c, p)));
    let room = non_negative(avail - given);
    let scale = if shares > room { room / shares } else { 1.0 };
    let rest = non_negative(room - shares);
    let count = |on: fn(&Column) -> bool| columns.iter().filter(|c| on(c)).count() as f32;
    let (autos, fixed) = (count(|c| c.pct.is_none() && !c.fixed), count(|c| c.fixed));
    // `total` is the width the takers have before.
    let grown = |w: f32, total: f32, n: f32| {
        if total > 0.0 {
            w + rest * w / total
        } else {
            w + rest / n
        }
    };
    columns
        .iter()
        .map(|c| {
            finite(match c.pct {
                Some(p) if autos + fixed > 0.0 => share(c, p) * scale,
                Some(p) => grown(share(c, p) * scale, shares * scale, columns.len() as f32),
                None if !c.fixed => rest / autos,
                None if autos > 0.0 => c.max,
                None => grown(c.max, given, fixed),
            })
        })
        .collect()
}

/// Automatic layout (CSS Tables 3 §3.9.3.1 "Distributing available width to columns"). Four
/// guesses, each at least as wide as the one before: every column at its minimum; the
/// percentage columns at their share of `avail`; the columns with a width at that too; the auto
/// columns at their maximum. A width between two guesses is that far between them, one over the
/// last is shared by the auto columns in proportion to their maximums, else by the columns with
/// a width, else by the percentage columns. (`avail` under the first guess overflows.)
fn distribute_auto(columns: &[Column], avail: f32) -> Vec<f32> {
    let guess = |step: usize| {
        let of = move |c: &Column| {
            let (from, to) = match c.pct {
                Some(p) => (1, p / 100.0 * avail),
                None if c.fixed => (2, c.max),
                None => (3, c.max),
            };
            if step >= from { to.max(c.min) } else { c.min }
        };
        columns.iter().map(of)
    };
    let mut below = 0;
    for step in 0..4 {
        let sum: f32 = guess(step).sum();
        if sum >= avail {
            if step == 0 {
                return guess(0).map(finite).collect();
            }
            let from: f32 = guess(below).sum();
            let t = (avail - from) / (sum - from);
            return guess(below)
                .zip(guess(step))
                .map(|(a, b)| finite(a + (b - a) * t))
                .collect();
        }
        below = step;
    }
    let sum: f32 = guess(3).sum();
    let kind = |c: &Column| match c.pct {
        Some(_) => 2,
        None if c.fixed => 1,
        None => 0,
    };
    let Some(takers) = columns.iter().map(kind).min() else {
        return Vec::new();
    };
    let weight = |c: &Column, w: f32| if kind(c) == takers { w } else { 0.0 };
    let total: f32 = columns
        .iter()
        .zip(guess(3))
        .map(|(c, w)| weight(c, w))
        .sum();
    let count = columns.iter().filter(|c| kind(c) == takers).count() as f32;
    let extra = avail - sum;
    columns
        .iter()
        .zip(guess(3))
        .map(|(c, w)| {
            let add = if total > 0.0 {
                extra * weight(c, w) / total
            } else if kind(c) == takers {
                extra / count
            } else {
                0.0
            };
            finite(w + add)
        })
        .collect()
}

/// Raises the sum of `part(c)` over `cols` to `target` by adding the difference to the columns
/// in proportion to their maximum widths (equally when those are 0): to the auto columns, or to
/// all of them when all are fixed. A spanning cell's width distribution (CSS 2.1 §17.5.2.2 leaves
/// it open).
fn grow_columns(cols: &mut [Column], target: f32, part: fn(&mut Column) -> &mut f32) {
    let cur: f32 = cols.iter_mut().map(|c| *part(c)).sum();
    if target <= cur {
        return;
    }
    let deficit = target - cur;
    let any_auto = cols.iter().any(|c| !c.fixed);
    let in_play = |c: &Column| !any_auto || !c.fixed;
    let total: f32 = cols.iter().filter(|c| in_play(c)).map(|c| c.max).sum();
    let n = cols.iter().filter(|c| in_play(c)).count().max(1) as f32;
    for c in cols.iter_mut() {
        if !in_play(c) {
            continue;
        }
        let add = if total > 0.0 {
            deficit * c.max / total
        } else {
            deficit / n
        };
        let w = part(c);
        *w = finite(*w + add);
    }
}

/// Raises the heights of `rows` so that they and the `gap`s between them add up to `target`, in
/// proportion to their heights (equally when all are 0).
fn grow_rows(rows: &mut [f32], target: f32, gap: f32) {
    let cur: f32 = rows.iter().sum::<f32>() + gap * (rows.len() as f32 - 1.0);
    if target <= cur {
        return;
    }
    let deficit = target - cur;
    let total: f32 = rows.iter().sum();
    let n = rows.len().max(1) as f32;
    for r in rows.iter_mut() {
        let add = if total > 0.0 {
            deficit * *r / total
        } else {
            deficit / n
        };
        *r = finite(*r + add);
    }
}

/// `min-width` / `max-width` of a cell, `<col>` or `<colgroup>` as border-box px bounds
/// (`None`: not set). Percentages, mixed `calc()` and the intrinsic keywords are treated as
/// `auto`, since they would need the table's width; `width: <percentage>` is unaffected.
fn px_limits(style: &ComputedStyle, edges: f32) -> (Option<f32>, Option<f32>) {
    let one = |v: LengthPercentageAuto| match SizeSpec::of(v.clone()) {
        SizeSpec::Px(px) if !matches!(v, LengthPercentageAuto::Auto) => {
            content_size(&LengthPercentageAuto::Px(px), None, edges, style.box_sizing)
                .map(|w| finite(w + edges))
        }
        _ => None,
    };
    // A `stretch(<length>)` limit on a table-internal box is its margin box (cells have no
    // margins), whatever `box-sizing`; a percentage or the bare `stretch` keyword would need
    // the table's width and is treated like a percentage / `auto` (see `cell_widths_of`).
    let limit = |kw: &SizeKeyword| match *kw {
        SizeKeyword::StretchLp(LengthPercentage::Px(px)) => Some(non_negative(finite(px))),
        _ => None,
    };
    (
        limit(&style.size_keywords.min_width).or_else(|| one(style.min_width.clone())),
        limit(&style.size_keywords.max_width).or_else(|| one(style.max_width.clone())),
    )
}

/// The border-box size a `stretch` / `stretch()` keyword gives a table-internal box (rows,
/// row groups, cells and captions): the argument (a percentage of `base`), or `base` for
/// `stretch`; table-internal margins do not apply, so this is the border box. `None` when `kw`
/// is not a stretch keyword or has no definite `base` (the property then acts as `auto`).
fn stretch_box(kw: &SizeKeyword, base: Option<f32>) -> Option<f32> {
    let size = match *kw {
        SizeKeyword::Stretch => base?,
        SizeKeyword::StretchLp(ref l) => {
            content_size(&lp_to_lpa(l), base, 0.0, BoxSizing::ContentBox)?
        }
        _ => return None,
    };
    Some(non_negative(finite(size)))
}

/// Applies a column's / cell's `min-width` and `max-width` (border-box px) to the bounds `min`
/// and `max`: the minimum raises both, the maximum caps `max`, and the minimum wins over the
/// maximum (CSS 2.1 §10.4, §17.5.2.2).
fn apply_limits(min: f32, max: f32, (lo, hi): (Option<f32>, Option<f32>)) -> (f32, f32) {
    let min = lo.map_or(min, |l| min.max(l));
    let mut max = max.max(min);
    if let Some(h) = hi {
        max = max.min(h);
    }
    (min, max.max(min))
}

/// The width bounds of one cell as a border box.
#[derive(Copy, Clone, Debug)]
struct CellWidths {
    min: f32,
    max: f32,
    /// The cell's `width` is definite.
    fixed: bool,
    /// The cell's `width` is a percentage.
    pct: Option<f32>,
}

/// The columns of table `style` from the widths of the cells of `g` (in grid order), and the
/// table's intrinsic widths (the columns and spacing, or the widest caption, `captions`).
fn table_metrics_of(
    style: &ComputedStyle,
    g: &Grid<'_>,
    widths: &[CellWidths],
    captions: Intrinsic,
) -> TableMetrics {
    let (sx, _) = spacing_of(style);
    let mut columns = vec![Column::default(); g.columns];
    let mut spanning: Vec<(&CellRef, CellWidths)> = Vec::new();
    let cells = g
        .groups
        .iter()
        .flat_map(|gr| &gr.rows)
        .flat_map(|r| &r.cells);
    for (cell, w) in cells.zip(widths) {
        if cell.colspan == 1 {
            let col = &mut columns[cell.col];
            col.fixed |= w.fixed;
            col.min = col.min.max(w.min);
            col.max = col.max.max(w.max);
            col.pct = match (col.pct, w.pct) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
        } else {
            spanning.push((cell, *w));
        }
    }
    for (i, col) in columns.iter_mut().enumerate() {
        match column_spec(g.col_defs.get(i)) {
            SizeSpec::Px(w) => {
                col.max = if col.fixed {
                    col.max.max(w)
                } else {
                    w.max(col.min)
                };
                col.fixed = true;
            }
            SizeSpec::Pct(p) => col.pct = Some(col.pct.map_or(p, |q| q.max(p))),
            SizeSpec::Auto => {}
        }
        let (min, max) = apply_limits(col.min, col.max, col_limits(g.col_defs.get(i)));
        col.min = min;
        col.max = max;
    }
    cut_percentages(&mut columns);
    // Narrow spans first, so that wider ones see the widths the narrow ones asked for.
    spanning.sort_by_key(|(c, _)| c.colspan);
    for (cell, w) in spanning {
        let cols = &mut columns[cell.col..cell.col + cell.colspan];
        let gaps = sx * (cell.colspan as f32 - 1.0);
        grow_columns(cols, non_negative(w.min - gaps), |c| &mut c.min);
        for c in cols.iter_mut() {
            c.max = c.max.max(c.min);
        }
        grow_columns(cols, non_negative(w.max - gaps), |c| &mut c.max);
    }
    let spacing = spacing_total(g.columns, sx);
    let min = columns.iter().map(|c| c.min).sum::<f32>() + spacing;
    let max = pct_max(&columns).max(columns.iter().map(|c| c.max).sum::<f32>()) + spacing;
    TableMetrics {
        columns,
        fixed_layout: false,
        intrinsic: Intrinsic::new(min.max(captions.min), finite(max).max(captions.min)),
    }
}

/// The width `<col>` / `<colgroup>` `def` asks for: the `col`'s own `width`, or, for a column
/// without `col` element (a `colgroup` standing for its `span`), the group's.
fn column_spec(def: Option<&ColDef<'_>>) -> SizeSpec {
    let Some(def) = def else {
        return SizeSpec::Auto;
    };
    match (def.col, def.group) {
        (Some((col, _)), _) => SizeSpec::of(col.style.width.clone()),
        (None, Some((group, _))) => SizeSpec::of(group.style.width.clone()),
        (None, None) => SizeSpec::Auto,
    }
}

/// `min-width` / `max-width` of the `<col>` of `def`, or of its `<colgroup>` for a column
/// without `col` element (as [`column_spec`]).
fn col_limits(def: Option<&ColDef<'_>>) -> (Option<f32>, Option<f32>) {
    let Some(def) = def else {
        return (None, None);
    };
    match (def.col, def.group) {
        (Some((col, _)), _) => px_limits(&col.style, 0.0),
        (None, Some((group, _))) => px_limits(&group.style, 0.0),
        (None, None) => (None, None),
    }
}

/// Cuts the percentages so that they add up to at most 100, in column order.
fn cut_percentages(columns: &mut [Column]) {
    let mut left = 100.0f32;
    for c in columns {
        if let Some(p) = c.pct {
            let p = if p.is_finite() {
                p.clamp(0.0, left)
            } else {
                0.0
            };
            c.pct = Some(p);
            left -= p;
        }
    }
}

/// The least column space in which every percentage column gets its percentage of at least its
/// maximum width and the other columns their maxima (0 without percentage columns).
fn pct_max(columns: &[Column]) -> f32 {
    let mut need = 0.0f32;
    let mut total = 0.0f32;
    let mut rest = 0.0f32;
    for c in columns {
        match c.pct {
            Some(p) => {
                total += p;
                if p > 0.0 {
                    need = need.max(c.max * 100.0 / p);
                }
            }
            None => rest += c.max,
        }
    }
    if total == 0.0 && need == 0.0 && rest == 0.0 {
        return 0.0;
    }
    if total < 100.0 && columns.iter().any(|c| c.pct.is_some()) {
        need = need.max(rest * 100.0 / (100.0 - total));
    }
    finite(need)
}

/// Whether `table-layout: fixed` applies to `style`: only when the `width` is not `auto`.
fn fixed_applies(style: &ComputedStyle) -> bool {
    style.table_layout == TableLayout::Fixed
        && (!matches!(style.width, LengthPercentageAuto::Auto)
            || matches!(
                style.size_keywords.width,
                SizeKeyword::Stretch | SizeKeyword::StretchLp(_)
            ))
}

/// A specified px width clamped by `min-width` / `max-width` (the minimum wins); other specs
/// (`auto`, percentages) are unchanged: the limits only apply to the widths the fixed algorithm
/// takes from the first row and the columns.
fn clamp_spec(spec: SizeSpec, (lo, hi): (Option<f32>, Option<f32>)) -> SizeSpec {
    match spec {
        SizeSpec::Px(w) => {
            let capped = hi.map_or(w, |h| w.min(h));
            SizeSpec::Px(finite(lo.map_or(capped, |l| capped.max(l))))
        }
        other => other,
    }
}

/// The columns of a `table-layout: fixed` table (§17.5.2.1): from the `<col>` elements first,
/// then from the cells of the first row, whose `width` plus padding and border is shared equally
/// by the columns they span. Nothing is measured.
fn fixed_metrics_of(style: &ComputedStyle, g: &Grid<'_>) -> TableMetrics {
    let n = g.columns;
    let mut specs: Vec<SizeSpec> = (0..n)
        .map(|i| {
            let def = g.col_defs.get(i);
            clamp_spec(column_spec(def), col_limits(def))
        })
        .collect();
    let mut extra = vec![0.0f32; n];
    let first = g.groups.iter().flat_map(|gr| &gr.rows).next();
    for cell in first.iter().flat_map(|r| &r.cells) {
        let cs = &cell.node.style;
        let share = match (&cs.size_keywords.width, SizeSpec::of(cs.width.clone())) {
            (SizeKeyword::StretchLp(LengthPercentage::Px(px)), _) => {
                let total = clamp_spec(SizeSpec::Px(non_negative(finite(*px))), px_limits(cs, 0.0));
                match total {
                    SizeSpec::Px(t) => Some(SizeSpec::Px(t / cell.colspan as f32)),
                    other => Some(other),
                }
            }
            (SizeKeyword::StretchLp(LengthPercentage::Percent(p)), _) => {
                Some(SizeSpec::Pct(p / cell.colspan as f32))
            }
            (_, SizeSpec::Px(_)) => {
                let edges = horizontal_edges(cs, 0.0);
                content_size(&cs.width, None, edges, cs.box_sizing).map(|w| {
                    let total = clamp_spec(SizeSpec::Px(finite(w + edges)), px_limits(cs, edges));
                    match total {
                        SizeSpec::Px(t) => SizeSpec::Px(t / cell.colspan as f32),
                        other => other,
                    }
                })
            }
            (_, SizeSpec::Pct(p)) => Some(SizeSpec::Pct(p / cell.colspan as f32)),
            (_, SizeSpec::Auto) => None,
        };
        if let Some(share) = share {
            // A percentage `width` is the cell's content width: its padding and border add to
            // the column (an erratum to CSS 2.1 §17.5.2.1, as in browsers), unless it is that of
            // the border box.
            let content = cs.box_sizing == lode_css::BoxSizing::ContentBox;
            let edge = if content && matches!(share, SizeSpec::Pct(_)) {
                finite(horizontal_edges(cs, 0.0) / cell.colspan as f32)
            } else {
                0.0
            };
            for i in cell.col..cell.col + cell.colspan {
                if specs[i] == SizeSpec::Auto {
                    specs[i] = share;
                    extra[i] = edge;
                }
            }
        }
    }
    let columns: Vec<Column> = specs
        .iter()
        .zip(&extra)
        .map(|(s, &pct_extra)| match *s {
            SizeSpec::Px(w) => Column {
                min: w,
                max: w,
                fixed: true,
                pct: None,
                pct_extra: 0.0,
            },
            SizeSpec::Pct(p) => Column {
                pct: Some(p),
                pct_extra,
                ..Column::default()
            },
            SizeSpec::Auto => Column::default(),
        })
        .collect();
    let (sx, _) = spacing_of(style);
    let sum = columns.iter().map(|c| c.max).sum::<f32>() + spacing_total(n, sx);
    let edges = horizontal_edges(style, 0.0);
    let own = content_size(&style.width, None, edges, style.box_sizing).unwrap_or(0.0);
    let w = finite(sum.max(own));
    TableMetrics {
        columns,
        fixed_layout: true,
        intrinsic: Intrinsic::new(w, w),
    }
}

/// Space taken by `border-spacing` across `columns` columns (before, between and after them).
fn spacing_total(columns: usize, spacing: f32) -> f32 {
    if columns == 0 {
        0.0
    } else {
        spacing * (columns as f32 + 1.0)
    }
}

/// `style`'s border and padding height plus its `height` (a minimum) as a border-box height.
/// `stretch` / `stretch()` on `height`, `min-height` and `max-height` resolve against `base`,
/// the table's definite content height (the grid area); without one they act as `auto`.
fn min_border_height(style: &ComputedStyle, cbw: f32, base: Option<f32>) -> f32 {
    let vedges = resolve_lp(&style.padding.top, cbw)
        + resolve_lp(&style.padding.bottom, cbw)
        + non_negative(style.border_width.top)
        + non_negative(style.border_width.bottom);
    let h = match stretch_box(&style.size_keywords.height, base) {
        Some(b) => b,
        None => match content_size(&style.height, None, vedges, style.box_sizing) {
            Some(h) => finite(h + vedges),
            None => 0.0,
        },
    };
    let h = match stretch_box(&style.size_keywords.max_height, base) {
        Some(cap) => h.min(cap),
        None => h,
    };
    match stretch_box(&style.size_keywords.min_height, base) {
        Some(floor) => h.max(floor),
        None => h,
    }
}

/// The `height` of a row or row group: a minimum. The padding, border and `box-sizing` of a row
/// do not apply; `stretch` keywords resolve like [`min_border_height`], against the table's
/// definite content height `base`.
fn row_height(style: &ComputedStyle, base: Option<f32>) -> f32 {
    let property = |kw: &SizeKeyword, v: &LengthPercentageAuto| -> Option<f32> {
        stretch_box(kw, base).or_else(|| content_size(v, None, 0.0, BoxSizing::ContentBox))
    };
    let k = &style.size_keywords;
    let h = property(&k.height, &style.height).unwrap_or(0.0);
    let h = match property(&k.max_height, &style.max_height) {
        Some(cap) => h.min(cap),
        None => h,
    };
    match property(&k.min_height, &style.min_height) {
        Some(floor) => h.max(floor),
        None => h,
    }
}

/// The style of a row or row group box: borders do not apply to them in the separated model
/// (§17.6.1).
fn internal_style(node: &BoxNode) -> SharedStyle {
    let mut s = node.style.clone();
    s.border_width = Edges::all(0.0);
    s
}

/// How a cell's content sits in its rows (CSS 2.1 §17.5.3).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CellAlign {
    Top,
    Middle,
    Bottom,
    Baseline,
}

fn cell_align(style: &ComputedStyle) -> CellAlign {
    match style.vertical_align {
        VerticalAlign::Top => CellAlign::Top,
        VerticalAlign::Middle => CellAlign::Middle,
        VerticalAlign::Bottom => CellAlign::Bottom,
        _ => CellAlign::Baseline,
    }
}

/// A laid out cell, before the rows have their final heights.
struct LaidCell<'b> {
    layout: LayoutBox,
    abs: Vec<PendingAbs<'b>>,
    row: usize,
    rowspan: usize,
    col: usize,
    colspan: usize,
    /// Border-box height as laid out (at least the cell's `height`).
    height: f32,
    align: CellAlign,
    /// Distance from the top of the border box to the first baseline (baseline cells).
    base_off: f32,
    /// Absolute first baseline, where the cell was laid out, of a cell that takes part in the
    /// baseline of its first row.
    baseline: Option<f32>,
    /// Laid out again for the final height of its rows: content that is taller overflows.
    again: bool,
    /// The table's definite content height for `stretch` on the cell, kept for relay layouts.
    stretch_base: Option<f32>,
}

/// The baseline of a row (CSS 2.1 §17.5.3): that of its cells aligned to it, else the lowest
/// bottom content edge of its cells, else the row's top.
struct RowBaseline {
    row: usize,
    top: f32,
    bottom: f32,
    aligned: Option<f32>,
    edge: Option<f32>,
}

impl RowBaseline {
    fn of(row: Option<usize>, tops: &[f32], heights: &[f32]) -> Option<Self> {
        let row = row?;
        let top = tops[row];
        Some(Self {
            row,
            top,
            bottom: finite(top + heights[row]),
            aligned: None,
            edge: None,
        })
    }

    /// Takes a cell that starts in `row`: its baseline if it is aligned to the row's, and how
    /// much border and padding is below its content.
    fn add(&mut self, row: usize, baseline: Option<f32>, below: f32) {
        if row != self.row {
            return;
        }
        let max = |a: Option<f32>, b: f32| Some(a.map_or(b, |a| a.max(b)));
        if let Some(b) = baseline {
            self.aligned = max(self.aligned, b);
        }
        self.edge = max(self.edge, finite(self.bottom - below));
    }

    fn get(&self) -> f32 {
        let edge = self.edge.map_or(self.top, |e| e.max(self.top));
        self.aligned.unwrap_or(edge)
    }
}

/// What the rows know while their cells are laid out.
#[derive(Debug)]
struct RowInfo {
    /// Where the row's top was while its cells were laid out.
    top: f32,
    /// Tallest top / middle / bottom aligned single-row cell, or the row's `height`.
    height: f32,
    /// Largest distance from the row top to the baseline of its baseline-aligned cells, and the
    /// largest from there to their bottoms.
    base: f32,
    below: f32,
}

impl RowInfo {
    fn total(&self) -> f32 {
        finite(self.height.max(self.base + self.below))
    }
}

struct Rows<'b> {
    cells: Vec<LaidCell<'b>>,
    rows: Vec<RowInfo>,
    /// The final heights of the rows (see [`row_heights`]).
    heights: Vec<f32>,
    /// Each row group's row index range and its `stretch` minimum height, if any.
    groups: Vec<(usize, usize, Option<f32>)>,
}

impl<'b> Rows<'b> {
    /// Nothing yet, with room for `rows` rows.
    #[inline(never)]
    fn boxed(rows: usize) -> Box<Self> {
        Box::new(Rows {
            cells: Vec::new(),
            rows: Vec::with_capacity(rows),
            heights: Vec::new(),
            groups: Vec::new(),
        })
    }

    /// Adds `row`, whose top is at `y`. `base` is the table's definite content height, which
    /// `stretch` on the row resolves against.
    #[inline(never)]
    fn start(&mut self, row: &RowRef<'_>, y: f32, base: Option<f32>) {
        self.rows.push(RowInfo {
            top: y,
            height: row_height(&row.node.style, base),
            base: 0.0,
            below: 0.0,
        });
    }

    /// Takes the layout `r` of `cell`, which sits in the columns `column`. `base`: see
    /// [`Rows::start`]. Out of line: off the recursive frame of `layout_cell`.
    #[inline(never)]
    fn absorb(
        &mut self,
        r: Box<BlockResult<'b>>,
        cell: &CellRef<'b>,
        column: (f32, f32),
        base: Option<f32>,
    ) {
        let laid = LaidCell::new(r, cell, column, base);
        let row = &mut self.rows[cell.row];
        if cell.rowspan == 1 {
            if laid.align == CellAlign::Baseline {
                row.base = row.base.max(laid.base_off);
                row.below = row.below.max(non_negative(laid.height - laid.base_off));
            } else {
                row.height = row.height.max(laid.height);
            }
        }
        self.cells.push(laid);
    }

    /// Replaces the cell number `k` by its layout `r` for the final height of its rows.
    #[inline(never)]
    fn replace(
        &mut self,
        k: usize,
        r: Box<BlockResult<'b>>,
        cell: &CellRef<'b>,
        column: (f32, f32),
    ) {
        let base = self.cells[k].stretch_base;
        self.cells[k] = LaidCell {
            again: true,
            height: self.cells[k].height,
            ..LaidCell::new(r, cell, column, base)
        };
    }
}

impl<'b> LaidCell<'b> {
    #[allow(clippy::boxed_local)] // moved out inside: the caller keeps only the pointer
    fn new(
        r: Box<BlockResult<'b>>,
        cell: &CellRef<'b>,
        column: (f32, f32),
        stretch_base: Option<f32>,
    ) -> Self {
        let r = *r;
        let mut layout = r.layout;
        let bb = layout.dimensions.border_box();
        let height = finite(bb.height.max(min_border_height(
            &cell.node.style,
            column.1,
            stretch_base,
        )));
        let align = match cell_align(&cell.node.style) {
            // A baseline-aligned cell that spans rows is aligned to the top, and so is one
            // without a line of text, which takes no part in the row's baseline.
            CellAlign::Baseline if cell.rowspan > 1 || r.first_baseline.is_none() => CellAlign::Top,
            a => a,
        };
        let content = layout.dimensions.content;
        let base_off = finite(r.first_baseline.unwrap_or(content.y + content.height) - bb.y);
        apply_relative(&mut layout, cell_cb(column));
        Self {
            layout,
            abs: r.abs,
            row: cell.row,
            rowspan: cell.rowspan,
            col: cell.col,
            colspan: cell.colspan,
            height,
            align,
            base_off,
            baseline: r
                .first_baseline
                .filter(|_| cell_align(&cell.node.style) == CellAlign::Baseline),
            again: false,
            stretch_base,
        }
    }
}

/// Which columns and rows of `g` (`columns` wide) `visibility: collapse` removes (CSS 2.1
/// §17.5.5): a row whose own or whose row group's `visibility` is `collapse`, a column whose
/// `<col>` or `<colgroup>` is (a collapsed group collapses its columns whatever they say). A
/// table that itself computes to `collapse` (inherited from an ancestor, so that it only acts
/// as `hidden`) collapses nothing.
fn collapsed_tracks(style: &ComputedStyle, g: &Grid<'_>, columns: usize) -> (Vec<bool>, Vec<bool>) {
    let mut colc = vec![false; columns];
    let mut rowc = vec![false; g.rows];
    if style.visibility == Visibility::Collapse {
        return (colc, rowc);
    }
    let is = |n: &BoxNode| n.style.visibility == Visibility::Collapse;
    for (i, d) in g.col_defs.iter().enumerate().take(columns) {
        colc[i] = d.group.is_some_and(|(n, _)| is(n)) || d.col.is_some_and(|(n, _)| is(n));
    }
    for gr in &g.groups {
        let group = is(gr.node);
        for r in &gr.rows {
            if let Some(f) = rowc.get_mut(r.index) {
                *f = group || is(r.node);
            }
        }
    }
    (colc, rowc)
}

/// The widths and left edges of the columns after collapsing `colc`, and how much narrower than
/// `area` the table gets: a collapsed column is 0 wide and takes no `border-spacing` (`sx`)
/// either, the columns after it move left, and the table loses the width of the collapsed
/// columns and their spacing (all of its width when every column is collapsed).
fn collapse_columns(
    colw: &[f32],
    colc: &[bool],
    grid_x: f32,
    sx: f32,
    area: TableArea,
) -> (Vec<f32>, Vec<f32>, f32) {
    let mut w = Vec::with_capacity(colw.len());
    let mut xs = Vec::with_capacity(colw.len() + 1);
    let mut x = grid_x;
    for (&cw, &c) in colw.iter().zip(colc) {
        xs.push(x);
        if c {
            w.push(0.0);
        } else {
            w.push(cw);
            x = finite(x + cw + sx);
        }
    }
    xs.push(finite(x - sx));
    let collapsed = colc.iter().filter(|&&c| c).count();
    let narrow = if collapsed == 0 {
        0.0
    } else if collapsed == colw.len() {
        area.width
    } else {
        non_negative(finite(area.width - (xs[colw.len()] + sx - area.x)))
    };
    (w, xs, narrow)
}

/// How many of the `count` tracks from `first` are not collapsed.
fn visible_tracks(flags: &[bool], first: usize, count: usize) -> usize {
    (first..first + count)
        .filter(|&i| !flags.get(i).copied().unwrap_or(false))
        .count()
}

/// The measured and placed table, built once per layout (boxed: off the recursive frames).
struct TableCtx<'b> {
    g: Grid<'b>,
    sy: f32,
    collapse: bool,
    /// Horizontal `border-spacing`.
    sx: f32,
    /// Column widths and left edges as the cells are laid out: collapsed columns count (their
    /// cells are laid out at the uncollapsed width). The last `colx` entry is the right edge of
    /// the last column.
    colw: Vec<f32>,
    colx: Vec<f32>,
    /// The same after `visibility: collapse`: a collapsed column is 0 wide and has no spacing.
    col_w: Vec<f32>,
    col_x: Vec<f32>,
    /// Which columns and rows are collapsed (`visibility: collapse`, CSS 2.1 §17.5.5).
    colc: Vec<bool>,
    rowc: Vec<bool>,
    /// How much narrower than the area the table is because of the collapsed columns.
    narrow: f32,
    grid_x: f32,
    /// The table's own border widths in the collapsing borders model (the outer halves of the
    /// border lines, see `table_grid`), zero otherwise: the captions lie outside them.
    outer: Edges<f32>,
    /// `direction: rtl`: column 0 is the rightmost, so the arrays above are mirrored (a column's
    /// entry is where that column is, whatever its index).
    rtl: bool,
    /// The table's definite content height, which `stretch` on rows, row groups and cells
    /// resolves against (`None`: indefinite, so they act as `auto`).
    area_height: Option<f32>,
}

impl TableCtx<'_> {
    /// The spanned column that is leftmost on the page.
    fn leftmost(&self, col: usize, colspan: usize) -> usize {
        if self.rtl { col + colspan - 1 } else { col }
    }

    /// x and width of the columns `cell` spans.
    fn cell_columns(&self, cell: &CellRef<'_>) -> (f32, f32) {
        let left = self.leftmost(cell.col, cell.colspan);
        let right = if self.rtl {
            cell.col
        } else {
            cell.col + cell.colspan - 1
        };
        let x = self.colx[left];
        (x, finite(self.colx[right] + self.colw[right] - x))
    }
}

/// Mirrors the columns' left edges `xs` (`colw.len() + 1` entries, the last the right edge of
/// the grid) within the grid, which starts at `grid_x`, for an `rtl` table. The last entry stays.
fn mirror_columns(colw: &[f32], xs: &mut [f32], grid_x: f32) {
    let total = xs.last().map_or(0.0, |&end| end - grid_x);
    for (x, &w) in xs.iter_mut().zip(colw) {
        *x = finite(grid_x + total - (*x - grid_x) - w);
    }
}

/// The captions below the grid, laid out where the grid will end (moved when it does).
#[derive(Default)]
struct BottomCaptions<'b> {
    boxes: Vec<LayoutBox>,
    abs: Vec<PendingAbs<'b>>,
    /// Where they were laid out and the height they take with their margins.
    start: f32,
    height: f32,
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// The flow of the in-flow block child `child`: a block-level table gets its shrink-to-fit
    /// or specified width here.
    #[inline]
    pub(crate) fn child_flow(&self, child: &BoxNode, cb: ContainingBlock) -> Flow {
        if child.style.display == Display::Table && matches!(child.content, BoxContent::Blocks(_)) {
            Flow::Table {
                width: self.table_width(child, cb.width),
            }
        } else {
            Flow::Normal
        }
    }

    /// The column metrics of table `b`, measured once.
    pub(crate) fn table_metrics(&self, b: &BoxNode) -> Rc<TableMetrics> {
        let key = std::ptr::from_ref(b) as usize;
        if !self.overridden(b)
            && let Some(m) = self.table_cache.borrow().get(&key)
        {
            return Rc::clone(m);
        }
        let m = Rc::new(self.measure_table(b));
        if !self.overridden(b) {
            self.table_cache.borrow_mut().insert(key, Rc::clone(&m));
        }
        m
    }

    /// The minimum and maximum width of `cell` as a border box, and whether its `width` is
    /// definite.
    #[inline(never)]
    fn cell_widths(&self, cell: &BoxNode) -> CellWidths {
        let c = self.content_intrinsic(cell);
        cell_widths_of(&cell.style, c)
    }

    /// The metrics of table `b`. A thin driver like [`Self::layout_table`]: measuring the cells
    /// and captions recurses into nested tables, so only those two loops are on the stack then.
    #[inline(never)]
    fn measure_table(&self, b: &BoxNode) -> TableMetrics {
        let BoxContent::Blocks(boxes) = &b.content else {
            return TableMetrics {
                columns: Vec::new(),
                fixed_layout: false,
                intrinsic: Intrinsic::default(),
            };
        };
        let g = grid_of(boxes, self.doc);
        let own = self.style_of(b);
        let style = &*own;
        if fixed_applies(style) {
            return fixed_metrics_of(style, &g);
        }
        let cells = self.measure_cells(&g);
        let captions = self.measure_captions(&g);
        table_metrics_of(style, &g, &cells, captions)
    }

    /// The width bounds of every placed cell of `g`, in grid order.
    #[inline(never)]
    fn measure_cells(&self, g: &Grid<'_>) -> Vec<CellWidths> {
        let mut out = Vec::new();
        for gr in &g.groups {
            for r in &gr.rows {
                for cell in &r.cells {
                    out.push(self.cell_widths(cell.node));
                }
            }
        }
        out
    }

    /// The widest caption's min- and max-content width (0 without captions).
    #[inline(never)]
    fn measure_captions(&self, g: &Grid<'_>) -> Intrinsic {
        let mut acc = Intrinsic::default();
        for cap in &g.captions {
            let o = self.outer_intrinsic(cap);
            acc = Intrinsic::new(acc.min.max(o.min), acc.max.max(o.max));
        }
        acc
    }

    /// Min-/max-content widths of a table's content box.
    pub(crate) fn table_intrinsic(&self, b: &BoxNode) -> Intrinsic {
        self.table_metrics(b).intrinsic
    }

    /// The used content width of a block-level table in a containing block `cbw` wide (CSS 2.1
    /// §17.5.2.2): its `width` (a border-box width under `box-sizing: border-box`, which the UA
    /// style sheet sets), or shrink-to-fit when `auto`, never below the minimum content width,
    /// then clamped by `min-width` / `max-width` (again not below the minimum).
    pub(crate) fn table_width(&self, b: &BoxNode, cbw: f32) -> f32 {
        let own = self.style_of(b);
        let style = &*own;
        let edges = horizontal_edges(style, cbw);
        let margins = resolve_margin(&style.margin.left, cbw).unwrap_or(0.0)
            + resolve_margin(&style.margin.right, cbw).unwrap_or(0.0);
        let room = crate::block::stretch_width(style, cbw);
        let k = &style.size_keywords;
        let c = self.table_intrinsic(b);
        let width = match k.width {
            SizeKeyword::Stretch => room.max(c.min),
            SizeKeyword::StretchLp(ref l) => {
                crate::block::stretch_lp_width(l, Some(cbw), edges, margins)
                    .unwrap_or(room)
                    .max(c.min)
            }
            _ => match content_size(&style.width, Some(cbw), edges, style.box_sizing) {
                Some(w) => w.max(c.min),
                None => c.min.max(room).min(c.max),
            },
        };
        let mut limits = size_limits(
            style,
            style.min_width.clone(),
            style.max_width.clone(),
            Some(cbw),
            edges,
        );
        let stretch_limit = |kw: &SizeKeyword, fallback: f32| match *kw {
            SizeKeyword::Stretch => room,
            SizeKeyword::StretchLp(ref l) => {
                crate::block::stretch_lp_width(l, Some(cbw), edges, margins).unwrap_or(fallback)
            }
            _ => fallback,
        };
        limits.0 = stretch_limit(&k.min_width, limits.0);
        limits.1 = stretch_limit(&k.max_width, limits.1);
        finite(clamp_size(width, limits).max(c.min))
    }

    /// Places the cells and sizes the columns of table `b` for `area`.
    #[inline(never)]
    fn table_ctx<'b>(&self, b: &BoxNode, boxes: &'b [BoxNode], area: TableArea) -> TableCtx<'b> {
        let metrics = self.table_metrics(b);
        let g = grid_of(boxes, self.doc);
        let own = self.style_of(b);
        let style = &*own;
        let (sx, sy) = spacing_of(style);
        let columns = metrics.columns.len();
        let colw = distribute(
            &metrics,
            non_negative(area.width - spacing_total(columns, sx)),
        );
        let grid_x = finite(area.x + sx);
        let mut colx = Vec::with_capacity(columns + 1);
        let mut x = grid_x;
        for w in &colw {
            colx.push(x);
            x = finite(x + w + sx);
        }
        colx.push(finite(x - sx));
        let (colc, rowc) = collapsed_tracks(style, &g, columns);
        let (col_w, mut col_x, narrow) = collapse_columns(&colw, &colc, grid_x, sx, area);
        let rtl = style.direction == lode_css::Direction::Rtl;
        if rtl {
            mirror_columns(&colw, &mut colx, grid_x);
            mirror_columns(&col_w, &mut col_x, grid_x);
        }
        TableCtx {
            g,
            sy,
            collapse: style.border_collapse == BorderCollapse::Collapse,
            sx,
            colw,
            colx,
            col_w,
            col_x,
            colc,
            rowc,
            narrow,
            grid_x,
            outer: area.outer,
            rtl,
            area_height: area.height,
        }
    }

    /// [`Self::table_ctx`] on the heap, off the recursive frame of [`Self::layout_table`].
    #[inline(never)]
    fn boxed_ctx<'b>(
        &self,
        b: &BoxNode,
        boxes: &'b [BoxNode],
        area: TableArea,
    ) -> Box<TableCtx<'b>> {
        Box::new(self.table_ctx(b, boxes, area))
    }

    /// Lays out the captions and the grid of table `b` (whose content is `boxes`) in `area`.
    ///
    /// A thin driver: the steps are out of line so that only small frames stay on the stack while
    /// the cells (and the tables nested in them) are laid out.
    #[inline(never)]
    pub(crate) fn layout_table<'b>(
        &self,
        b: &'b BoxNode,
        boxes: &'b [BoxNode],
        area: TableArea,
    ) -> TableOut<'b> {
        let ctx = self.boxed_ctx(b, boxes, area);
        let head = self.table_head(&ctx, area);
        let mut laid = self.table_rows(&ctx, finite(head.grid_top + ctx.sy));
        row_heights(&ctx, &mut laid, area.height);
        // A percentage counts as a height here even where there is nothing it is of.
        let definite =
            area.height.is_some() || !matches!(b.style.height, LengthPercentageAuto::Auto);
        if definite {
            self.relay_cells::<true>(&ctx, &mut laid);
        } else {
            self.relay_cells::<false>(&ctx, &mut laid);
        }
        Self::table_finish(self, b, &ctx, laid, area, head)
    }

    /// The result so far (the captions above the grid) and where the grid starts. Out of line and
    /// boxed, like the other steps: the state lives across the layout of the rows.
    #[inline(never)]
    fn table_head<'b>(&self, ctx: &TableCtx<'b>, area: TableArea) -> Box<TableHead<'b>> {
        let mut out = TableOut {
            children: Vec::new(),
            height: 0.0,
            abs: Vec::new(),
            first_baseline: None,
            last_baseline: None,
            narrow: ctx.narrow,
        };
        let mut bottom = BottomCaptions::default();
        // The captions are as wide as the table is after collapsing columns. The table box of a
        // collapsed table has the outer halves of the border lines as its border; the captions
        // are outside that border (CSS 2.1 §17.4: the wrapper box holds the captions and the
        // table box), so they start above it and span its border box.
        let o = ctx.outer;
        let caption_area = TableArea {
            outer: Edges::all(0.),
            x: finite(area.x - o.left),
            y: finite(area.y - o.top),
            width: non_negative(area.width - ctx.narrow + o.left + o.right),
            height: area.height,
        };
        let grid_top =
            finite(self.table_captions(&ctx.g, caption_area, &mut out, &mut bottom) + o.top);
        Box::new(TableHead {
            out,
            bottom,
            grid_top,
        })
    }

    /// Gives the table its final geometry once its rows are laid out.
    #[allow(clippy::boxed_local)] // moved out inside: the caller keeps only the pointer
    #[inline(never)]
    fn table_finish<'b>(
        engine: &BlockLayout<'_, T>,
        b: &BoxNode,
        ctx: &TableCtx<'b>,
        laid: Box<Rows<'b>>,
        area: TableArea,
        head: Box<TableHead<'b>>,
    ) -> TableOut<'b> {
        let TableHead {
            mut out,
            bottom,
            grid_top,
        } = *head;
        table_assemble(engine, b, ctx, *laid, (area, grid_top), bottom, &mut out);
        out
    }

    /// Lays out the captions with `caption-side: top` above the grid, and those with `bottom`
    /// into `bottom` (where the grid would end if it were empty). Returns the y where the grid
    /// starts.
    #[inline(never)]
    fn table_captions<'b>(
        &self,
        g: &Grid<'b>,
        area: TableArea,
        out: &mut TableOut<'b>,
        bottom: &mut BottomCaptions<'b>,
    ) -> f32 {
        let cb = ContainingBlock {
            x: area.x,
            width: area.width,
            height: None,
            rtl: false,
            justify_items: lode_css::AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        let top: Vec<&BoxNode> = g
            .captions
            .iter()
            .copied()
            .filter(|c| c.style.caption_side == CaptionSide::Top)
            .collect();
        let end = self.caption_run(&top, cb, area.y, &mut out.children, &mut out.abs);
        let below: Vec<&BoxNode> = g
            .captions
            .iter()
            .copied()
            .filter(|c| c.style.caption_side == CaptionSide::Bottom)
            .collect();
        bottom.start = end;
        let after = self.caption_run(&below, cb, end, &mut bottom.boxes, &mut bottom.abs);
        bottom.height = finite(after - end);
        end
    }

    /// Lays out `captions` one below the other from `y`, collapsing their margins. Returns the y
    /// below the last one including its bottom margin.
    #[inline(never)]
    fn caption_run<'b>(
        &self,
        captions: &[&'b BoxNode],
        cb: ContainingBlock,
        y: f32,
        children: &mut Vec<LayoutBox>,
        abs: &mut Vec<PendingAbs<'b>>,
    ) -> f32 {
        let mut cursor = y;
        let mut pending = CollapsedMargin::default();
        for cap in captions {
            let r = self.layout_block(cap, cb, cursor, pending, Flow::Normal);
            abs.extend(r.abs);
            let mut cap_box = r.layout;
            if !r.collapsed_through {
                let bb = cap_box.dimensions.border_box();
                cursor = finite(bb.y + bb.height);
            }
            pending = r.margin_out;
            apply_relative(&mut cap_box, cb);
            children.push(cap_box);
        }
        finite(cursor + pending.resolve())
    }

    /// Lays out every row top to bottom, the first row's top at `y`. The rows are as tall as
    /// their single-row cells make them; spans and extra table height come later.
    #[inline(never)]
    fn table_rows<'b>(&self, ctx: &TableCtx<'b>, y: f32) -> Box<Rows<'b>> {
        let mut laid = Rows::boxed(ctx.g.rows);
        let mut y = y;
        for group in &ctx.g.groups {
            let first = group.rows.first().map_or(0, |r| r.index);
            let end = group.rows.last().map_or(first, |r| r.index + 1);
            let target = row_height(&group.node.style, ctx.area_height);
            laid.groups
                .push((first, end, (target > 0.0).then_some(target)));
            for row in &group.rows {
                laid.start(row, y, ctx.area_height);
                self.layout_row(ctx, row, &mut laid);
                y = finite(y + laid.rows[row.index].total() + ctx.sy);
            }
        }
        laid
    }

    /// Lays out the cells that start in `row`, whose top is `laid.rows[row.index].top`; the
    /// cells are not stretched yet.
    #[inline(never)]
    fn layout_row<'b>(&self, ctx: &TableCtx<'b>, row: &RowRef<'b>, laid: &mut Rows<'b>) {
        for cell in &row.cells {
            let column = ctx.cell_columns(cell);
            let r = self.layout_cell(cell.node, column, laid.rows[cell.row].top, None);
            laid.absorb(r, cell, column, ctx.area_height);
        }
    }

    /// Lays out the cell `node` in the columns `column` (x, width) at the top `y` of its row.
    /// `base`: see [`Flow::Cell`].
    #[inline(never)]
    fn layout_cell<'b>(
        &self,
        node: &'b BoxNode,
        column: (f32, f32),
        y: f32,
        base: Option<f32>,
    ) -> Box<BlockResult<'b>> {
        let flow = Flow::Cell {
            width: column.1,
            base,
        };
        self.layout_block(node, cell_cb(column), y, CollapsedMargin::default(), flow)
    }

    /// Lays out the cells with percentage heights in them again, now that the rows have their
    /// heights (see [`cell_base`]), as long as the budget for flex items lasts: tables in tables
    /// would double the work per level.
    #[inline(never)]
    fn relay_cells<'b, const DEFINITE: bool>(&self, ctx: &TableCtx<'b>, laid: &mut Rows<'b>) {
        let rows = ctx.g.groups.iter().flat_map(|gr| &gr.rows);
        for (k, cell) in rows.flat_map(|row| &row.cells).enumerate() {
            let Some(base) = cell_base(ctx, cell, (laid, k), DEFINITE) else {
                continue;
            };
            let budget = self.flex_budget.get();
            if budget == 0 || self.flex_relayout_work.get() == 0 {
                return;
            }
            self.flex_budget.set(budget - 1);
            let before = self.block_layouts.get();
            let column = ctx.cell_columns(cell);
            let r = self.layout_cell(cell.node, column, laid.rows[cell.row].top, Some(base));
            laid.replace(k, r, cell, column);
            self.charge_relayout(before);
        }
    }
}

/// The containing block of a cell in the columns `column` (x, width).
fn cell_cb((x, width): (f32, f32)) -> ContainingBlock {
    ContainingBlock {
        x,
        width,
        height: None,
        rtl: false,
        justify_items: lode_css::AlignItems::Stretch,
        trim_start: false,
        trim_end: false,
    }
}

/// The final heights of the rows of `laid`, in a table whose own height is `height`.
#[inline(never)]
fn row_heights(ctx: &TableCtx<'_>, laid: &mut Rows<'_>, height: Option<f32>) {
    let (cells, infos) = (&laid.cells, &laid.rows);
    let n = infos.len();
    let sy = ctx.sy;
    let mut rh: Vec<f32> = infos.iter().map(RowInfo::total).collect();
    // Cells that span rows add what they are taller than their rows, fewest rows first.
    let mut spanning: Vec<usize> = (0..cells.len()).filter(|&k| cells[k].rowspan > 1).collect();
    spanning.sort_by_key(|&k| cells[k].rowspan);
    for k in spanning {
        let c = &cells[k];
        grow_rows(&mut rh[c.row..c.row + c.rowspan], c.height, sy);
    }
    let collapsed_row = |i: usize| ctx.rowc.get(i).copied().unwrap_or(false);
    // A row group's `stretch` height is a minimum on its rows together.
    for &(first, end, target) in &laid.groups {
        if let Some(target) = target
            && end > first
            && end <= rh.len()
        {
            grow_rows(&mut rh[first..end], target, sy);
        }
    }
    // Collapsed rows were sized like the others (cells that span into them count) and now give
    // their height back.
    for (i, h) in rh.iter_mut().enumerate() {
        if collapsed_row(i) {
            *h = 0.0;
        }
    }
    let nv = (0..n).filter(|&i| !collapsed_row(i)).count();
    let rows_h: f32 = rh.iter().sum();
    let grid_h = if nv == 0 {
        0.0
    } else {
        finite(rows_h + sy * (nv as f32 + 1.0))
    };
    // A definite table height is a minimum on the grid, excluding captions.
    let extra = if nv == 0 {
        0.0
    } else {
        non_negative(height.unwrap_or(0.0) - grid_h)
    };
    if extra > 0.0 {
        for (i, h) in rh.iter_mut().enumerate() {
            let share = if rows_h > 0.0 {
                extra * *h / rows_h
            } else if collapsed_row(i) {
                0.0
            } else {
                extra / nv as f32
            };
            *h = finite(*h + share);
        }
    }
    laid.heights = rh;
}

/// The content height that percentage heights in `cell`, the number `k` of `laid`, are of once
/// the rows have their heights. `None` when there is none in it, or no height that makes them count:
/// a length for the cell, or any for the table (`definite`).
#[inline(never)]
fn cell_base(
    ctx: &TableCtx<'_>,
    cell: &CellRef<'_>,
    (laid, k): (&Rows<'_>, usize),
    definite: bool,
) -> Option<f32> {
    let kw = &cell.node.style.size_keywords;
    let counts = definite
        || matches!(cell.node.style.height, LengthPercentageAuto::Px(_))
        || matches!(
            (&kw.height, &kw.min_height),
            (SizeKeyword::StretchLp(LengthPercentage::Px(_)), _)
                | (_, SizeKeyword::StretchLp(LengthPercentage::Px(_)))
        );
    let mut budget = crate::flex::HEIGHT_READERS;
    if !counts || !crate::flex::height_read_below(cell.node, &mut budget) {
        return None;
    }
    let rows = visible_tracks(&ctx.rowc, cell.row, cell.rowspan);
    let span: f32 = laid.heights[cell.row..cell.row + cell.rowspan].iter().sum();
    let d = &laid.cells[k].layout.dimensions;
    let edges = d.border_box().height - d.content.height;
    let gaps = ctx.sy * (rows as f32 - 1.0).max(0.0);
    Some(non_negative(finite(span + gaps - edges)))
}

/// The captions above the grid of a table being laid out ([`BlockLayout::table_head`]).
struct TableHead<'b> {
    out: TableOut<'b>,
    bottom: BottomCaptions<'b>,
    grid_top: f32,
}

/// The width bounds of a cell with `style` whose content measures `c`. Out of line: it keeps the
/// locals of the measuring off the recursive frame of [`BlockLayout::cell_widths`].
#[inline(never)]
fn cell_widths_of(style: &ComputedStyle, c: Intrinsic) -> CellWidths {
    let edges = horizontal_edges(style, 0.0);
    let min = finite(c.min + edges);
    let mut max = finite(c.max + edges).max(min);
    let mut fixed = false;
    let mut pct = match SizeSpec::of(style.width.clone()) {
        SizeSpec::Pct(p) => Some(p),
        _ => None,
    };
    if let Some(w) = content_size(&style.width, None, edges, style.box_sizing) {
        // A definite `width` is the cell's maximum, never below its minimum.
        max = finite(w + edges).max(min);
        fixed = true;
    }
    // `width: stretch(L)`: a length is the cell's border box (margins do not apply to cells and
    // the stretch-fit size ignores `box-sizing`); a percentage is a share of the table's column
    // space like `width: <percentage>`. A bare `stretch` needs the table's width, so it behaves
    // as `auto` while the columns are measured.
    match style.size_keywords.width {
        SizeKeyword::StretchLp(LengthPercentage::Px(px)) => {
            max = non_negative(finite(px)).max(min);
            fixed = true;
        }
        SizeKeyword::StretchLp(LengthPercentage::Percent(p)) => pct = Some(p),
        _ => {}
    }
    let (min, max) = apply_limits(min, max, px_limits(style, edges));
    CellWidths {
        min,
        max,
        fixed,
        pct,
    }
}

/// The first matching cluster in each cell line defines the decimal stop. A
/// missing separator acts like one after the content. Use shaped advances so a
/// proportional font, a styled span or a multi-byte separator keeps its own width.
fn column_stop(line: &crate::LineBox, separator: char) -> Option<(f32, f32, f32)> {
    if line.vertical || line.fragments.is_empty() {
        return None;
    }
    let mut left = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    let mut stop = None;
    for f in &line.fragments {
        left = left.min(f.origin.x);
        right = right.max(f.origin.x + f.width);
        if stop.is_none()
            && let Some(byte) = f.text.find(separator)
        {
            let mut x = f.origin.x;
            for g in f.glyphs.iter() {
                if g.cluster as usize == byte {
                    stop = Some(x);
                    break;
                }
                x += g.x_advance;
            }
        }
    }
    for a in &line.atomics {
        let r = a.layout.dimensions.border_box();
        left = left.min(r.x);
        right = right.max(r.x + r.width);
    }
    let x = stop.unwrap_or(right);
    Some((x, x - left, right - x))
}

/// Compute a common range for each column before shifting any line. Two linear
/// passes, with one entry per participating column and separator.
fn align_columns(cells: &mut [LaidCell<'_>]) {
    let mut ranges = std::collections::HashMap::new();
    for cell in cells.iter() {
        let Some(ch) = cell.layout.style.text_align_char else {
            continue;
        };
        for line in &cell.layout.lines {
            let Some((_, before, after)) = column_stop(line, ch) else {
                continue;
            };
            let (lo, hi) = ranges
                .entry((cell.col, ch))
                .or_insert((f32::NEG_INFINITY, f32::INFINITY));
            *lo = lo.max(line.rect.x + before);
            *hi = hi.min(line.rect.x + line.rect.width - after);
        }
    }
    for cell in cells {
        let Some(ch) = cell.layout.style.text_align_char else {
            continue;
        };
        let Some(&(lo, hi)) = ranges.get(&(cell.col, ch)) else {
            continue;
        };
        let style = &cell.layout.style;
        let rtl = style.direction == lode_css::Direction::Rtl;
        use lode_css::TextAlign::*;
        let target = match style.text_align.of_text() {
            Center => (lo + hi) * 0.5,
            Right => hi,
            Start if rtl => hi,
            End if !rtl => hi,
            _ => lo,
        };
        for line in &mut cell.layout.lines {
            let Some((x, before, after)) = column_stop(line, ch) else {
                continue;
            };
            let min = line.rect.x + before;
            let max = line.rect.x + line.rect.width - after;
            let dx = finite(target.max(min).min(max.max(min)) - x);
            let rect = line.rect;
            crate::coords::shift_lines(std::slice::from_mut(line), dx, 0.);
            line.rect = rect;
            for atom in &mut line.atomics {
                translate(&mut atom.layout, dx, 0.);
            }
        }
    }
}

/// Gives the table its final geometry: row heights (spans and extra table height), the cells'
/// positions and alignment, the row and row group boxes, the captions below the grid and the
/// collapsed border lines. Nothing is laid out here, so it never recurses.
#[inline(never)]
fn table_assemble<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &BoxNode,
    ctx: &TableCtx<'b>,
    laid: Rows<'b>,
    (area, grid_top): (TableArea, f32),
    mut bottom: BottomCaptions<'b>,
    out: &mut TableOut<'b>,
) {
    let Rows {
        mut cells,
        rows: infos,
        heights: rh,
        groups: _,
    } = laid;
    align_columns(&mut cells);
    let n = infos.len();
    let sy = ctx.sy;
    let collapsed_row = |i: usize| ctx.rowc.get(i).copied().unwrap_or(false);
    // Cells that start in or span only collapsed tracks are not shown.
    cells.retain(|c| {
        visible_tracks(&ctx.rowc, c.row, c.rowspan) > 0
            && visible_tracks(&ctx.colc, c.col, c.colspan) > 0
    });
    let nv = (0..n).filter(|&i| !collapsed_row(i)).count();
    // Final row tops; `tops[n]` is the bottom of the grid with the spacing below the last row.
    let mut tops = Vec::with_capacity(n + 1);
    let mut y = finite(grid_top + sy);
    for (i, h) in rh.iter().enumerate() {
        tops.push(y);
        if !collapsed_row(i) {
            y = finite(y + h + sy);
        }
    }
    tops.push(y);
    let grid_bottom = if nv == 0 {
        finite(grid_top + area.height.unwrap_or(0.))
    } else {
        tops[n]
    };

    let mut first = RowBaseline::of((0..n).find(|&i| !collapsed_row(i)), &tops, &rh);
    let mut last = RowBaseline::of((0..n).rfind(|&i| !collapsed_row(i)), &tops, &rh);
    for cell in &mut cells {
        let info = &infos[cell.row];
        let dy = finite(tops[cell.row] - info.top);
        // The rows and columns the cell shows in: a cell that spans collapsed tracks keeps its
        // layout at the uncollapsed size, starts where its first track now is and is clipped to
        // the tracks that remain.
        let vis_rows = visible_tracks(&ctx.rowc, cell.row, cell.rowspan);
        let vis_cols = visible_tracks(&ctx.colc, cell.col, cell.colspan);
        let span_h = finite(
            rh[cell.row..cell.row + cell.rowspan].iter().sum::<f32>()
                + sy * (vis_rows as f32 - 1.0).max(0.0),
        );
        let span_w = finite(
            ctx.col_w[cell.col..cell.col + cell.colspan]
                .iter()
                .sum::<f32>()
                + ctx.sx * (vis_cols as f32 - 1.0).max(0.0),
        );
        let lead = ctx.leftmost(cell.col, cell.colspan);
        let dx = finite(ctx.col_x[lead] - ctx.colx[lead]);
        let content = cell.layout.dimensions.content;
        let bb = cell.layout.dimensions.border_box();
        let free = non_negative(span_h - bb.height);
        let v = match cell.align {
            CellAlign::Top => 0.0,
            CellAlign::Middle => free / 2.0,
            CellAlign::Bottom => free,
            CellAlign::Baseline => non_negative(info.base - cell.base_off).min(free),
        };
        let shift = finite(dy + v);
        // The box stretches over its rows; its content moves by `v` within.
        if shift != 0.0 || dx != 0.0 {
            translate(&mut cell.layout, dx, shift);
        }
        let clip_x = vis_cols < cell.colspan;
        let clip_y = vis_rows < cell.rowspan;
        let d = &mut cell.layout.dimensions.content;
        d.y = finite(content.y + dy);
        d.height = if clip_y || cell.again {
            non_negative(finite(content.height + span_h - bb.height))
        } else {
            finite(content.height + free)
        };
        if clip_x {
            d.width = non_negative(finite(content.width + span_w - bb.width));
            cell.layout.style.overflow_x = Overflow::Hidden;
        }
        if clip_y {
            cell.layout.style.overflow_y = Overflow::Hidden;
        }
        for p in &mut cell.abs {
            p.shift(dx, shift);
        }
        let below = finite(bb.y + bb.height - content.y - content.height);
        for row in first.iter_mut().chain(&mut last) {
            row.add(cell.row, cell.baseline.map(|b| finite(b + shift)), below);
        }
        if !ctx.collapse
            && cell.layout.style.empty_cells == EmptyCells::Hide
            && is_empty_box(&cell.layout)
        {
            hide_box_painting(&mut cell.layout.style);
        }
    }

    out.first_baseline = first.map(|r| r.get());
    out.last_baseline = last.map(|r| r.get());

    // A cell is a child of the last row it spans, after the rows it spans in paint order.
    cells.sort_by_key(|c| c.row + c.rowspan);
    let mut cells = cells.into_iter().peekable();
    let columns = ctx.colw.len();
    let grid_w = if columns == 0 {
        0.0
    } else {
        non_negative(finite(ctx.col_x[columns] - ctx.grid_x))
    };
    let cb = ContainingBlock {
        x: ctx.grid_x,
        width: grid_w,
        height: None,
        rtl: false,
        justify_items: lode_css::AlignItems::Stretch,
        trim_start: false,
        trim_end: false,
    };
    column_backgrounds(ctx, &tops, &rh, &mut out.children);
    let mut group_abs: Vec<PendingAbs<'_>> = Vec::new();
    for group in &ctx.g.groups {
        let mut rows_out = Vec::with_capacity(group.rows.len());
        for row in &group.rows {
            let mut children = Vec::new();
            let mut row_abs: Vec<PendingAbs<'_>> = Vec::new();
            while let Some(mut c) = cells.next_if(|c| c.row + c.rowspan == row.index + 1) {
                // A positioned cell is a containing block for its out-of-flow descendants
                // (CSS 2.1 §10.1); the others pass them to the row.
                if c.layout.style.position == Position::Static {
                    row_abs.append(&mut c.abs);
                } else {
                    let cb = c.layout.dimensions.padding_box();
                    let owner = c.layout.node;
                    let rest = engine.claim(
                        std::mem::take(&mut c.abs),
                        cb,
                        owner,
                        crate::block::ClaimTarget::Box(&mut c.layout),
                        false,
                    );
                    row_abs.extend(rest);
                }
                children.push(c.layout);
            }
            let top = tops[row.index];
            for a in &row.node.abs {
                row_abs.push(PendingAbs::new(&a.node, ctx.grid_x, top));
            }
            let (row_box, rest) = internal_box(
                row.node,
                Rect {
                    x: ctx.grid_x,
                    y: top,
                    width: grid_w,
                    height: rh[row.index],
                },
                children,
                cb,
                engine,
                row_abs,
            );
            group_abs.extend(rest);
            rows_out.push(row_box);
        }
        if rows_out.is_empty() {
            continue;
        }
        // A group spans from its first row's top to its last row's bottom.
        let first = rows_out[0].dimensions.content.y;
        let last = rows_out.last().map_or(first, |r| {
            r.dimensions.content.y + r.dimensions.content.height
        });
        for a in &group.node.abs {
            group_abs.push(PendingAbs::new(&a.node, ctx.grid_x, first));
        }
        let (group_box, rest) = internal_box(
            group.node,
            Rect {
                x: ctx.grid_x,
                y: first,
                width: grid_w,
                height: finite(last - first),
            },
            rows_out,
            cb,
            engine,
            std::mem::take(&mut group_abs),
        );
        out.abs.extend(rest);
        out.children.push(group_box);
    }

    // Bottom captions sit below the grid border in both border models.
    let delta = finite(grid_bottom + ctx.outer.bottom - bottom.start);
    for c in &mut bottom.boxes {
        translate(c, 0.0, delta);
    }
    for p in &mut bottom.abs {
        p.shift(0.0, delta);
    }
    out.abs.append(&mut bottom.abs);
    out.children.append(&mut bottom.boxes);
    if let Some(BoxExtra::Collapsed(c)) = b.extra.as_deref()
        && c.rows == n
        && c.cols == columns
    {
        collapsed_lines(c, ctx, &tops, &mut out.children);
    }
    out.height = finite(grid_bottom - area.y + bottom.height).max(area.height.unwrap_or(0.0));
}

/// Whether `style` paints a background.
fn paints_background(style: &ComputedStyle) -> bool {
    !style.background_color.is_transparent()
        || !style.background_image.is_empty()
        || style.background_urls.iter().any(Option::is_some)
}

/// The box painting the background of `style` over `rect`.
fn background_box(style: &ComputedStyle, rect: Rect) -> LayoutBox {
    let mut s = lode_css::SharedStyle::default();
    s.display = Display::Block;
    s.visibility = style.visibility;
    s.background_color = style.background_color;
    s.background_image = style.background_image.clone();
    s.background_urls = style.background_urls.clone();
    s.background_sets = style.background_sets.clone();
    s.background_layers = style.background_layers.clone();
    s.background_color_clip = style.background_color_clip;
    LayoutBox {
        kind: BoxKind::AnonymousBlock,
        node: None,
        order: Default::default(),
        style: s,
        dimensions: Dimensions {
            content: rect,
            ..Dimensions::default()
        },
        children: Children::default(),
        lines: Default::default(),
        marker: None,
        replaced: None,
        tracks: None,
    }
}

/// A box painting `style`'s background over `rect` (the cells it shows on) while positioning
/// its images in `area`, the whole column or column group (CSS 2.1 §17.5.1, CSS Backgrounds 3
/// §3.6: the positioning area is the column (group) box, the cells are only where it shows).
/// A wider `area` is a box with `overflow: hidden` over `rect` holding the background box of
/// `area`.
fn column_background_box(style: &ComputedStyle, rect: Rect, area: Rect) -> LayoutBox {
    if area == rect {
        return background_box(style, rect);
    }
    let mut clip = background_box(&ComputedStyle::default(), rect);
    clip.style.overflow_x = lode_css::Overflow::Hidden;
    clip.style.overflow_y = lode_css::Overflow::Hidden;
    clip.children.push(background_box(style, area));
    clip
}

/// Boxes for the backgrounds of the column groups and columns (CSS 2.1 §17.5.1: above the table,
/// below the row groups), pushed to `out`: for each column its group's, then its own, over the
/// cells of the column. A run is the rows of one cell that spans them, or any run of rows with
/// cells in this column when there is no spacing between rows. Images are positioned in the
/// whole column or column group, over all the rows. At most
/// [`MAX_COLUMN_BACKGROUND_BOXES`] boxes.
#[inline(never)]
fn column_backgrounds(ctx: &TableCtx<'_>, tops: &[f32], rh: &[f32], out: &mut Vec<LayoutBox>) {
    let defs = &ctx.g.col_defs;
    let paints = |d: &ColDef<'_>| {
        d.group.is_some_and(|(b, _)| paints_background(&b.style))
            || d.col.is_some_and(|(b, _)| paints_background(&b.style))
    };
    let cols = ctx.colw.len();
    let n = rh.len();
    if !defs.iter().take(cols).any(paints) || n == 0 {
        return;
    }
    // The cell at each slot.
    let mut slot = vec![u32::MAX; n * cols];
    let cells = ctx
        .g
        .groups
        .iter()
        .flat_map(|gr| &gr.rows)
        .flat_map(|r| &r.cells);
    for (k, c) in cells.enumerate() {
        for r in c.row..(c.row + c.rowspan).min(n) {
            slot[r * cols + c.col..r * cols + c.col + c.colspan].fill(k as u32);
        }
    }
    let mut made = 0usize;
    // The horizontal extent of the columns an element (its id) covers.
    let (top, bottom) = (tops[0], finite(tops[n - 1] + rh[n - 1]));
    let area_of = |id: usize, group: bool| {
        let covered =
            |d: &ColDef<'_>| if group { d.group } else { d.col }.is_some_and(|(_, i)| i == id);
        let ids = (0..cols).filter(|&c| defs.get(c).is_some_and(covered));
        let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
        for c in ids {
            left = left.min(ctx.col_x[c]);
            right = right.max(ctx.col_x[c] + ctx.col_w[c]);
        }
        Rect {
            x: left,
            y: top,
            width: finite(right - left),
            height: finite(bottom - top),
        }
    };
    for (ci, def) in defs.iter().enumerate().take(cols) {
        let layers: Vec<(&ComputedStyle, Rect)> = [(def.group, true), (def.col, false)]
            .into_iter()
            .filter_map(|(d, group)| d.map(|(b, id)| (&*b.style, area_of(id, group))))
            .filter(|(s, _)| paints_background(s))
            .collect();
        if layers.is_empty() || ctx.colc[ci] {
            continue;
        }
        let mut r = 0;
        while r < n {
            let first = slot[r * cols + ci];
            if first == u32::MAX {
                r += 1;
                continue;
            }
            let mut e = r;
            while e + 1 < n {
                let next = slot[(e + 1) * cols + ci];
                if next == u32::MAX || (ctx.sy > 0.0 && next != first) {
                    break;
                }
                e += 1;
            }
            let rect = Rect {
                x: ctx.col_x[ci],
                y: tops[r],
                width: ctx.col_w[ci],
                height: finite(tops[e] + rh[e] - tops[r]),
            };
            for (style, area) in &layers {
                if made >= MAX_COLUMN_BACKGROUND_BOXES {
                    return;
                }
                made += 1;
                out.push(column_background_box(style, rect, *area));
            }
            r = e + 1;
        }
    }
}

/// Whether a laid out cell has nothing to show (no boxes, text, atomic boxes or marker): its
/// background and borders are not painted under `empty-cells: hide`.
fn is_empty_box(b: &LayoutBox) -> bool {
    b.children.is_empty()
        && b.marker.is_none()
        && b.lines.iter().all(|l| {
            l.fragments.is_empty()
                && l.atomics.is_empty()
                && l.inline_boxes.iter().all(|ib| ib.silent)
        })
}

/// Removes a box's own background, borders and shadow from painting (its layout stays).
fn hide_box_painting(style: &mut ComputedStyle) {
    style.background_color = Color::TRANSPARENT;
    style.background_image.clear();
    style.background_urls.clear();
    style.background_sets.clear();
    style.background_layers.clear();
    style.box_shadow.clear();
    style.border_style = Edges::all(BorderStyle::None);
    style.border_image = lode_css::StyleGroup::default();
}

/// Boxes that paint the resolved border lines of a collapsed table, as children of the table:
/// one box per run of equal segments along a grid line, with only the border on the side of the
/// line set (so they paint like any border: dashed, double and so on). `colx` and `rowy` are the
/// positions of the vertical and horizontal grid lines. A segment ends at the middle of the line
/// it meets; the ends reach over the crossing line's half width, so that corners are filled
/// (horizontal lines are painted last and win the corner square).
fn collapsed_lines(
    c: &CollapsedBorders,
    ctx: &TableCtx<'_>,
    rowy: &[f32],
    out: &mut Vec<LayoutBox>,
) {
    let (rows, cols) = (c.rows, c.cols);
    // A collapsed row or column paints none of its line segments; the lines around it stay as
    // resolved (no re-resolution against the neighbours), so they sit on top of each other.
    // The grid's column of the column `k` counted from the left.
    let phys = |k: usize| if c.rtl { cols - 1 - k } else { k };
    let gone = |flags: &[bool], i: usize| flags.get(i).copied().unwrap_or(false);
    let none = |l: Line| Line { width: 0.0, ..l };
    let v = |i: usize, r: usize| {
        let l = c.vertical[i * rows + r];
        if gone(&ctx.rowc, r) { none(l) } else { l }
    };
    let h = |j: usize, k: usize| {
        let l = c.horizontal[j * cols + k];
        if gone(&ctx.colc, phys(k)) { none(l) } else { l }
    };
    // The left edges of the columns from the left, the last entry the right edge of the grid.
    let colx: Vec<f32> = (0..=cols)
        .map(|k| {
            if k == cols {
                ctx.col_x[cols]
            } else {
                ctx.col_x[phys(k)]
            }
        })
        .collect();
    for (i, &x) in colx.iter().enumerate() {
        // The widest horizontal line at the vertex of vertical line `i` and horizontal line `j`.
        let meet = |j: usize| {
            let left = if i > 0 { h(j, i - 1).width } else { 0.0 };
            let right = if i < cols { h(j, i).width } else { 0.0 };
            left.max(right)
        };
        let mut r = 0;
        while r < rows {
            let line = v(i, r);
            if line.width <= 0.0 {
                r += 1;
                continue;
            }
            let mut e = r + 1;
            while e < rows && v(i, e) == line {
                e += 1;
            }
            let start = rowy[r] - half_before(meet(r));
            let end = rowy[e] + half_after(meet(e));
            out.push(line_box(true, line, x, start, end - start));
            r = e;
        }
    }
    for (j, &y) in rowy.iter().enumerate().take(rows + 1) {
        let meet = |k: usize| {
            let above = if j > 0 { v(k, j - 1).width } else { 0.0 };
            let below = if j < rows { v(k, j).width } else { 0.0 };
            above.max(below)
        };
        let mut k = 0;
        while k < cols {
            let line = h(j, k);
            if line.width <= 0.0 {
                k += 1;
                continue;
            }
            let mut e = k + 1;
            while e < cols && h(j, e) == line {
                e += 1;
            }
            let start = colx[k] - half_before(meet(k));
            let end = colx[e] + half_after(meet(e));
            out.push(line_box(false, line, y, start, end - start));
            k = e;
        }
    }
}

/// The box of one run of a border line centred on `pos` (x for a vertical line, y for a
/// horizontal one), from `start` for `len` px along it.
fn line_box(vertical: bool, line: Line, pos: f32, start: f32, len: f32) -> LayoutBox {
    let w = finite(line.width);
    let lo = half_before(w);
    let mut style = lode_css::SharedStyle::default();
    style.display = Display::Block;
    let mut dimensions = Dimensions::default();
    if vertical {
        style.border_width.left = w;
        style.border_style.left = line.style;
        style.border_color.left = line.color;
        dimensions.border = EdgeSizes {
            left: w,
            ..EdgeSizes::default()
        };
        dimensions.content = Rect {
            x: finite(pos - lo + w),
            y: finite(start),
            width: 0.0,
            height: non_negative(finite(len)),
        };
    } else {
        style.border_width.top = w;
        style.border_style.top = line.style;
        style.border_color.top = line.color;
        dimensions.border = EdgeSizes {
            top: w,
            ..EdgeSizes::default()
        };
        dimensions.content = Rect {
            x: finite(start),
            y: finite(pos - lo + w),
            width: non_negative(finite(len)),
            height: 0.0,
        };
    }
    LayoutBox {
        kind: BoxKind::AnonymousBlock,
        node: None,
        order: Default::default(),
        style,
        dimensions,
        children: Children::default(),
        lines: Default::default(),
        marker: None,
        replaced: None,
        tracks: None,
    }
}

/// The box of a row or row group at (`x`, `y`), `width` by `height`, holding `children`.
fn internal_box<'b, T: TextSystem>(
    node: &BoxNode,
    rect: Rect,
    children: Vec<LayoutBox>,
    cb: ContainingBlock,
    engine: &BlockLayout<'_, T>,
    abs: Vec<PendingAbs<'b>>,
) -> (LayoutBox, Vec<PendingAbs<'b>>) {
    let mut b = LayoutBox {
        kind: node.kind,
        node: node.node,
        order: node.order,
        style: internal_style(node),
        dimensions: Dimensions {
            content: rect,
            ..Dimensions::default()
        },
        children: Children::default(),
        lines: Default::default(),
        marker: None,
        replaced: None,
        tracks: None,
    };
    // A positioned row group or row is a containing block for its out-of-flow descendants
    // (CSS 2.1 §10.1). The padding box is taken before the relative offset is applied, so
    // the claimed boxes (children) move with the box.
    b.children = children.into();
    let rest = if node.style.position == Position::Static {
        abs
    } else {
        engine.claim(
            abs,
            b.dimensions.padding_box(),
            node.node,
            crate::block::ClaimTarget::Box(&mut b),
            false,
        )
    };
    apply_relative(&mut b, cb);
    (b, rest)
}
