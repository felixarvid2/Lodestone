//! Multi-column layout (CSS Multicol 1) on top of the single-column block layout.
//!
//! There is no fragmentation engine. A multicol container lays its content out once as one tall
//! column of the used column width ([`resolve_columns`], §3.4), then this module chooses where to
//! break that column and moves each slice into its own column:
//!
//! * Break opportunities are only between sibling block boxes and between line boxes (never
//!   inside a line). A box is monolithic and moves whole (it can overflow its column, and is
//!   clipped there) when it is a table, a non-linear flex or grid container, clips its overflow, is
//!   transformed or filtered, is an inline-block, a float, an out-of-flow box, an inner multicol
//!   container, has no children and no lines, or is nested deeper than [`MAX_FRAG_DEPTH`] boxes
//!   inside the container. `break-before` / `break-after` `column`, `always` and `all` force a
//!   break before / after the box (a candidate marked `forced`; a forced break at the start of
//!   the content is ignored, and one that needs more columns than `column-count` overflows into
//!   additional columns, up to [`MAX_COLUMNS`]). `break-before` / `break-after` `avoid` and
//!   `avoid-column`, and `break-inside: avoid` and `avoid-column`, mark break opportunities
//!   inside the box (or before / after it) as avoided: filling a column picks the latest
//!   non-avoided fitting opportunity while one exists, so an unbreakable box that does not fit
//!   in the rest of a column moves whole to the next one; when no non-avoided opportunity fits
//!   the avoided one is taken (a box taller than a column is still cut). A forced break wins
//!   over avoid. Line breaks inside a block keep at least its `orphans` lines in the
//!   column before the break and at least its `widows` lines at the top of the next column
//!   (within a block, the lines between two breaks keep both); when no fitting break can
//!   satisfy them the rules are given up and the block is cut anyway. The page break keywords
//!   (`page`, `left`, `right`, `recto`, `verso`, `avoid-page`) have no effect on screen.
//! * `column-fill: balance` (and `auto` with an auto height) searches the smallest column height
//!   that fits the content in `column-count` columns (a bounded bisection over the break
//!   opportunities). With a definite height (`height`, else `max-height`) the columns are at most
//!   that tall: `auto` fills sequentially, `balance` balances up to that height, and content that
//!   still does not fit goes into overflow columns to the inline end, [`MAX_COLUMNS`] in all.
//!   Whatever is left past the last column stays in it (and is clipped).
//! * A box that crosses a break is cut into one fragment per column (like `box-decoration-break:
//!   slice`; `clone` is not applied to column fragments): the cut edges have no border, padding,
//!   margin or rounded corners, the background covers the fragment. The margin between two boxes
//!   at a break is truncated (the next column starts at the border edge of the box that follows),
//!   and so is the last margin of the content. A list marker stays with the first fragment.
//! * The fragments of a column are translated into place and wrapped in an anonymous box that
//!   clips vertically to the column; column rules are boxes with a left border in the gaps
//!   between two columns that have content (painted by the ordinary border painter).

use std::collections::BTreeMap;

use lode_css::{
    BorderRadius, BorderStyle, BreakBetween, BreakInside, Color, ColumnFill, ColumnSpan,
    ComputedStyle, Display, Float, LengthPercentage, LengthPercentageAuto, MAX_COLUMN_COUNT,
    Overflow, Position,
};

use crate::box_gen::{AbsChild, BoxContent, BoxNode};
use crate::text_system::{finite, non_negative};
use crate::{BoxKind, Children, Dimensions, EdgeSizes, LayoutBox, LineBox, Rect, translate};

/// The most columns a container lays out, overflow columns included.
pub(crate) const MAX_COLUMNS: usize = MAX_COLUMN_COUNT as usize;
/// The most `column-span: all` children of one container that split its columns; further ones
/// act as `column-span: none`.
pub(crate) const MAX_SPANNERS: usize = 64;
/// Boxes nested deeper than this inside a container are not cut across columns.
pub(crate) const MAX_FRAG_DEPTH: usize = 64;
/// Bisection steps of the balancing search.
const BALANCE_STEPS: usize = 40;
/// Tolerance for comparing positions.
const EPS: f32 = 1e-3;

/// The used number and width of the columns (CSS Multicol 1 §3.4).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct Columns {
    pub count: usize,
    pub width: f32,
}

/// The used column count and width for a container `avail` px wide with gap `gap`, from the
/// computed `column-count` and `column-width` (at least one is not `auto`), §3.4:
///
/// * only a count `N`: `width = max(0, (avail - (N - 1) gap) / N)`;
/// * a width `W` (with an `auto` count, or a count as the maximum):
///   `N = max(1, floor((avail + gap) / (W + gap)))` (at most the count), then
///   `width = (avail + gap) / N - gap`.
///
/// The count never exceeds [`MAX_COLUMNS`].
pub(crate) fn resolve_columns(
    avail: f32,
    count: Option<u32>,
    width: Option<f32>,
    gap: f32,
) -> Columns {
    let avail = non_negative(finite(avail));
    let gap = non_negative(finite(gap));
    let cap = MAX_COLUMNS as f32;
    let n = match (count, width) {
        (None, None) => 1.0,
        (Some(n), None) => (n as f32).clamp(1.0, cap),
        (count, Some(w)) => {
            let fit = ((avail + gap) / (w.max(f32::MIN_POSITIVE) + gap))
                .floor()
                .clamp(1.0, cap);
            count.map_or(fit, |c| fit.min((c as f32).clamp(1.0, cap)))
        }
    };
    let width = match (count, width) {
        (Some(_), None) => (avail - (n - 1.0) * gap) / n,
        _ => (avail + gap) / n - gap,
    };
    Columns {
        count: n as usize,
        width: non_negative(finite(width)),
    }
}

/// A block-level in-flow child with `column-span: all` (a float is not a spanner).
pub(crate) fn is_spanner(child: &BoxNode) -> bool {
    child.style.column_span == ColumnSpan::All && child.style.float == Float::None
}

/// Whether `s` is a multicol container laid out by [`crate::block`]: flex, grid and table
/// containers are laid out by their own modules even when they set `column-count` or
/// `column-width`.
fn is_multicol_container(s: &ComputedStyle) -> bool {
    s.is_multicol()
        && !s.display.is_table()
        && !s.display.is_table_internal()
        && !s.is_grid_layout()
        && !matches!(s.display, Display::Flex | Display::InlineFlex)
}

/// Whether a `column-span: all` descendant can be promoted through `w`: an in-flow block-level
/// box (a float included) whose children are block boxes. Flex, grid, table, replaced, inner
/// multicol and out-of-flow boxes are boundaries: a spanner inside one stays there.
fn promotes_through(w: &BoxNode) -> bool {
    let s = &w.style;
    matches!(
        s.display,
        Display::Block
            | Display::FlowRoot
            | Display::ListItem
            | Display::FlowRootListItem
            | Display::RunIn
    ) && !s.is_multicol()
        && !crate::box_gen::is_out_of_flow(s)
        && !matches!(
            w.extra.as_deref(),
            Some(crate::box_gen::BoxExtra::Replaced(_))
        )
        && matches!(&w.content, BoxContent::Blocks(_))
}

/// A box that [`split_wrapper`] produces for the parent of a split wrapper: a fragment of the
/// wrapper, or a promoted spanner that escapes it.
enum Piece {
    Normal(BoxNode),
    Span(BoxNode),
}

/// What [`split_wrapper`] produces while walking a wrapper's children: an ordinary child box or
/// a spanner that escapes the wrapper, each with the index of the original child it came from.
enum Step {
    Child(BoxNode),
    Span(BoxNode),
}

/// One fragment of a split wrapper before it becomes a [`BoxNode`].
struct Fragment {
    children: Vec<BoxNode>,
    abs: Vec<AbsChild>,
}

/// Promotes `column-span: all` spanners nested in in-flow block boxes and floats to direct
/// children of the multicol container `b` (CSS Multicol 1 §3.1), splitting each ancestor box
/// around them into fragments. Direct spanners and the first [`MAX_SPANNERS`] descendants in
/// tree order are promoted; later ones stay where they are and act as `column-span: none`.
///
/// The work is a single iterative pre-order walk of the box tree, and each wrapper is visited
/// once by [`split_wrapper`], so promotion is linear in the boxes of the container. Promotion
/// descends at most [`MAX_FRAG_DEPTH`] wrapper levels (like the column cut). An ancestor split
/// into several fragments loses its margin, border, padding and rounded corners on the cut side
/// (like a box sliced across columns), keeps its out-of-flow children with the fragment they
/// were anchored in, and is dropped on a side that holds no child unless it has a visible edge
/// there. A spanner inside a flex, grid, table, replaced, out-of-flow or inner multicol box, or
/// nested deeper than [`MAX_FRAG_DEPTH`] wrappers, is not promoted (those are boundaries).
pub(crate) fn promote_spanners(root: &mut BoxNode) {
    // Pre-order, iterative: an outer multicol container is transformed before its children,
    // and the boxes it leaves in the tree (including inner multicol containers) are then
    // visited and transformed in turn. An explicit stack keeps the walk within a fixed frame.
    let mut stack = vec![root];
    while let Some(b) = stack.pop() {
        // There is no spanner in it (`Builder::watch`).
        if b.whole.depth != 0 {
            continue;
        }
        if is_multicol_container(&b.style) {
            promote_container(b);
        }
        match &mut b.content {
            BoxContent::Blocks(children) => stack.extend(children.iter_mut()),
            BoxContent::Inline(items) => {
                for item in items.iter_mut() {
                    if let crate::box_gen::InlineItem::Atomic(a) = item {
                        stack.push(&mut a.node);
                    }
                }
            }
        }
        stack.extend(b.abs.iter_mut().map(|a| &mut a.node));
    }
}

/// Promotes the nested spanners of the multicol container `b` into its direct children.
fn promote_container(b: &mut BoxNode) {
    let BoxNode {
        content,
        abs: box_abs,
        ..
    } = b;
    let BoxContent::Blocks(children) = content else {
        return;
    };
    let old = std::mem::take(children);
    let mut cap = MAX_SPANNERS;
    let mut out = Vec::with_capacity(old.len());
    // Where each boundary between the original children ends up after fragments and promoted
    // spanners are inserted (the out-of-flow children anchor to these boundaries).
    let mut bounds = Vec::with_capacity(old.len() + 1);
    for child in old {
        bounds.push(out.len());
        if cap > 0 && is_spanner(&child) {
            cap -= 1;
            out.push(child);
        } else if cap > 0 && promotes_through(&child) {
            for piece in split_wrapper(child, &mut cap, 1) {
                match piece {
                    Piece::Normal(c) | Piece::Span(c) => out.push(c),
                }
            }
        } else {
            out.push(child);
        }
    }
    bounds.push(out.len());
    for a in box_abs.iter_mut() {
        let at = a.anchor.min(bounds.len().saturating_sub(1));
        a.anchor = bounds.get(at).copied().unwrap_or(0);
    }
    *children = out;
}

/// Splits the wrapper `w` around the `column-span: all` descendants it contains, returning the
/// order in which its fragments and promoted spanners take its place (a single unchanged
/// [`Piece::Normal`] when it holds none). `cap` is the remaining spanner budget of the multicol
/// container and is decremented for each spanner promoted. `depth` bounds the recursion at
/// [`MAX_FRAG_DEPTH`] levels, like the fragment depth of the column cut.
fn split_wrapper(mut w: BoxNode, cap: &mut usize, depth: usize) -> Vec<Piece> {
    let BoxContent::Blocks(children) =
        std::mem::replace(&mut w.content, BoxContent::Blocks(Vec::new()))
    else {
        return vec![Piece::Normal(w)];
    };
    let n = children.len();
    let mut steps: Vec<(usize, Step)> = Vec::with_capacity(n);
    for (k, child) in children.into_iter().enumerate() {
        if *cap > 0 && is_spanner(&child) {
            *cap -= 1;
            steps.push((k, Step::Span(child)));
        } else if *cap > 0 && depth < MAX_FRAG_DEPTH && promotes_through(&child) {
            let pieces = split_wrapper(child, cap, depth + 1);
            let mut split = false;
            for piece in &pieces {
                if matches!(piece, Piece::Span(_)) {
                    split = true;
                }
            }
            if split {
                for piece in pieces {
                    match piece {
                        Piece::Normal(c) => steps.push((k, Step::Child(c))),
                        Piece::Span(s) => steps.push((k, Step::Span(s))),
                    }
                }
            } else if let Some(Piece::Normal(c)) = pieces.into_iter().next() {
                steps.push((k, Step::Child(c)));
            }
        } else {
            steps.push((k, Step::Child(child)));
        }
    }
    if !steps.iter().any(|(_, s)| matches!(s, Step::Span(_))) {
        let children: Vec<BoxNode> = steps
            .into_iter()
            .filter_map(|(_, step)| match step {
                Step::Child(c) => Some(c),
                Step::Span(_) => None,
            })
            .collect();
        w.content = BoxContent::Blocks(children);
        return vec![Piece::Normal(w)];
    }
    // The out-of-flow children of the wrapper, grouped by the boundary they anchor to.
    let mut buckets: BTreeMap<usize, Vec<AbsChild>> = BTreeMap::new();
    for a in std::mem::take(&mut w.abs) {
        buckets.entry(a.anchor.min(n)).or_default().push(a);
    }
    // A side of the wrapper with no content but with a visible block-start / block-end edge
    // still gets an empty fragment, so that the edge stays on its side of the spanner.
    let top_edge = has_vertical_edge(&w.style, true);
    let bottom_edge = has_vertical_edge(&w.style, false);
    enum Slot {
        Frag(Fragment),
        Span(BoxNode),
    }
    let mut slots: Vec<Slot> = Vec::with_capacity(steps.len());
    let mut cur_children: Vec<BoxNode> = Vec::new();
    let mut cur_abs: Vec<AbsChild> = Vec::new();
    let flush =
        |slots: &mut Vec<Slot>, cur_children: &mut Vec<BoxNode>, cur_abs: &mut Vec<AbsChild>| {
            if !cur_children.is_empty() || !cur_abs.is_empty() {
                slots.push(Slot::Frag(Fragment {
                    children: std::mem::take(cur_children),
                    abs: std::mem::take(cur_abs),
                }));
            }
        };
    for (origin, step) in steps {
        while let Some(&key) = buckets.keys().next() {
            if key > origin {
                break;
            }
            if let Some(v) = buckets.remove(&key) {
                for mut a in v {
                    a.anchor = cur_children.len();
                    cur_abs.push(a);
                }
            }
        }
        match step {
            Step::Child(c) => cur_children.push(c),
            Step::Span(s) => {
                flush(&mut slots, &mut cur_children, &mut cur_abs);
                if slots.is_empty() && top_edge {
                    slots.push(Slot::Frag(Fragment {
                        children: Vec::new(),
                        abs: Vec::new(),
                    }));
                }
                slots.push(Slot::Span(s));
            }
        }
    }
    for (_, v) in std::mem::take(&mut buckets) {
        for mut a in v {
            a.anchor = cur_children.len();
            cur_abs.push(a);
        }
    }
    if cur_children.is_empty() && cur_abs.is_empty() {
        if bottom_edge && matches!(slots.last(), Some(Slot::Span(_))) {
            slots.push(Slot::Frag(Fragment {
                children: Vec::new(),
                abs: Vec::new(),
            }));
        }
    } else {
        slots.push(Slot::Frag(Fragment {
            children: cur_children,
            abs: cur_abs,
        }));
    }
    let BoxNode {
        kind,
        node,
        order,
        style,
        mut extra,
        inline_relative,
        mut first_line,
        content: _,
        abs: _,
        whole: _,
        mark: _,
    } = w;
    let fragments = slots.iter().filter(|s| matches!(s, Slot::Frag(_))).count();
    let mut seen = 0usize;
    let mut out = Vec::with_capacity(slots.len());
    for slot in slots {
        match slot {
            Slot::Span(s) => out.push(Piece::Span(s)),
            Slot::Frag(f) => {
                let first = seen == 0;
                let last = seen + 1 == fragments;
                seen += 1;
                out.push(Piece::Normal(BoxNode {
                    kind,
                    node,
                    order,
                    style: fragment_style(&style, first, last),
                    content: BoxContent::Blocks(f.children),
                    extra: if first { extra.take() } else { None },
                    abs: f.abs,
                    inline_relative: inline_relative
                        .as_ref()
                        .map(|e| e.to_vec().into_boxed_slice()),
                    first_line: if first { first_line.take() } else { None },
                    whole: Default::default(),
                    mark: Default::default(),
                }));
            }
        }
    }
    out
}

/// Whether a computed length is zero.
fn lp_zero(v: &LengthPercentage) -> bool {
    match v {
        LengthPercentage::Px(x) => *x == 0.0,
        LengthPercentage::Percent(p) => *p == 0.0,
        LengthPercentage::Calc(_) => false,
    }
}

/// Whether a computed length or `auto` is zero.
fn lpa_zero(v: &LengthPercentageAuto) -> bool {
    match v {
        LengthPercentageAuto::Px(x) => *x == 0.0,
        LengthPercentageAuto::Percent(p) => *p == 0.0,
        LengthPercentageAuto::Auto => true,
        _ => false,
    }
}

/// Whether the block-start (`top`) or block-end edge of `s` would take space or paint when the
/// box has no content: a border, padding or margin there.
fn has_vertical_edge(s: &ComputedStyle, top: bool) -> bool {
    let (border, padding, margin) = if top {
        (s.border_width.top, &s.padding.top, &s.margin.top)
    } else {
        (s.border_width.bottom, &s.padding.bottom, &s.margin.bottom)
    };
    border > 0.0 || !lp_zero(padding) || !lpa_zero(margin)
}

/// The style of a fragment of a wrapper split by `column-span: all`: a side it continues from
/// keeps its margin, border, padding and rounded corners; a cut side loses them, as in
/// [`slice_box`].
fn fragment_style(style: &lode_css::SharedStyle, first: bool, last: bool) -> lode_css::SharedStyle {
    let cut_top = !first;
    let cut_bottom = !last;
    if !cut_top && !cut_bottom {
        return style.clone();
    }
    let mut s = style.clone();
    if cut_top {
        s.margin.top = LengthPercentageAuto::Px(0.0);
        s.padding.top = LengthPercentage::Px(0.0);
        s.border_width.top = 0.0;
        s.border_radius.top_left = BorderRadius::ZERO.top_left;
        s.border_radius.top_right = BorderRadius::ZERO.top_right;
    }
    if cut_bottom {
        s.margin.bottom = LengthPercentageAuto::Px(0.0);
        s.padding.bottom = LengthPercentage::Px(0.0);
        s.border_width.bottom = 0.0;
        s.border_radius.bottom_left = BorderRadius::ZERO.bottom_left;
        s.border_radius.bottom_right = BorderRadius::ZERO.bottom_right;
    }
    s
}

/// What [`layout_columns`] needs to know about the container.
pub(crate) struct Input {
    /// The content laid out as one column: block children or lines.
    pub children: Vec<LayoutBox>,
    pub lines: Vec<LineBox>,
    /// Content box: left edge, top, and the bottom of the single-column content.
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
    pub columns: Columns,
    pub gap: f32,
    /// The definite content height (`height`, else `max-height`), if any.
    pub height: Option<f32>,
    /// The content immediately precedes a `column-span: all` box, so it is balanced even
    /// with `column-fill: auto` (CSS Multicol 1 §7.1).
    pub always_balance: bool,
}

/// The container's new children and the height the columns take.
pub(crate) struct Output {
    pub children: Vec<LayoutBox>,
    pub height: f32,
}

/// What a line break candidate knows about its block's `orphans` and `widows`.
#[derive(Copy, Clone, Debug)]
struct LineRule {
    /// Index of the block's line list (each list has its own counter of lines in the current
    /// column).
    block: usize,
    /// The number of lines before the break in the block (1..total).
    line: usize,
    /// The block's line count in the single-column layout.
    total: usize,
    orphans: usize,
    widows: usize,
}

/// A place the column may break: before a block or line at `top`, after content reaching
/// `prev_bottom`. `forced` makes the break mandatory (a `break-before` / `break-after` of
/// `column`, `always` or `all` on the box or the one before it). `avoid` asks to avoid the
/// break (an `avoid` / `avoid-column` break value on the box or the one before it, or
/// `break-inside: avoid` / `avoid-column` on an ancestor inside the container); it is never
/// set on a forced candidate. `line` holds the `orphans` / `widows` rule for a break between
/// two lines of a block.
#[derive(Copy, Clone, Debug)]
struct Candidate {
    top: f32,
    prev_bottom: f32,
    forced: bool,
    avoid: bool,
    line: Option<LineRule>,
}

#[derive(Default)]
struct Collect {
    cands: Vec<Candidate>,
    /// The lowest bottom edge of the content visited so far.
    last_bottom: f32,
    /// The number of line lists that got a [`LineRule`] block index.
    line_blocks: usize,
    /// The top and the bottom margin edge of the floats.
    floats: Vec<(f32, f32)>,
}

impl Collect {
    fn leaf(&mut self, bottom: f32) {
        self.last_bottom = self.last_bottom.max(finite(bottom));
    }

    /// Records a break opportunity at `top`. `floor` is the start of the content. A forced
    /// break wins over `avoid`.
    fn candidate(
        &mut self,
        top: f32,
        floor: f32,
        forced: bool,
        avoid: bool,
        line: Option<LineRule>,
    ) {
        let avoid = avoid && !forced;
        let prev = self.cands.last().map_or(floor, |c| c.top);
        if top <= prev + EPS {
            // A forced or avoided break at the same place as an earlier candidate marks it;
            // one at the start of the content is ignored.
            if let Some(c) = self.cands.last_mut()
                && (c.top - top).abs() <= EPS
            {
                if forced {
                    c.forced = true;
                    c.avoid = false;
                } else if avoid && !c.forced {
                    c.avoid = true;
                }
                if line.is_some() && c.line.is_none() {
                    c.line = line;
                }
            }
            return;
        }
        let prev_bottom = self
            .cands
            .last()
            .map_or(self.last_bottom, |c| c.prev_bottom.max(self.last_bottom));
        self.cands.push(Candidate {
            top: finite(top),
            prev_bottom,
            forced,
            avoid,
            line,
        });
    }

    /// Floats are not cut: a column that a float starts in holds all of it, but for one taller than
    /// the columns can be (`height`), which is clipped wherever it is.
    fn hold_floats(&mut self, height: Option<f32>) {
        if let Some(h) = height {
            self.floats.retain(|f| f.1 - f.0 <= h + EPS);
        }
        self.floats.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut floats = self.floats.iter().peekable();
        let mut lowest = f32::NEG_INFINITY;
        for c in &mut self.cands {
            while let Some(f) = floats.next_if(|f| f.0 < c.top - EPS) {
                lowest = lowest.max(f.1);
            }
            c.prev_bottom = c.prev_bottom.max(lowest);
        }
        for f in &self.floats {
            self.last_bottom = self.last_bottom.max(f.1);
        }
    }

    /// Drops break opportunities at or past the end of the content: nothing follows them, so
    /// taking one (forced or not) would only make an empty trailing column.
    fn trim_end(&mut self) {
        while self
            .cands
            .last()
            .is_some_and(|c| c.top >= self.last_bottom - EPS)
        {
            self.cands.pop();
        }
    }
}

/// Whether `v` forces a column break: `column`, and the context-free `always` and `all`. The
/// page break keywords have no effect on screen.
fn forces_column(v: BreakBetween) -> bool {
    matches!(
        v,
        BreakBetween::Column | BreakBetween::Always | BreakBetween::All
    )
}

/// Whether `v` asks to avoid a column break: `avoid` and `avoid-column`. `avoid-page` has
/// no effect on screen.
fn avoids_column(v: BreakBetween) -> bool {
    matches!(v, BreakBetween::Avoid | BreakBetween::AvoidColumn)
}

/// Whether `break-inside` asks to avoid a column break inside the box: `avoid` and
/// `avoid-column`. `avoid-page` and `avoid-region` have no effect on screen.
fn avoids_inside(v: BreakInside) -> bool {
    matches!(v, BreakInside::Avoid | BreakInside::AvoidColumn)
}

fn out_of_flow(b: &LayoutBox) -> bool {
    matches!(b.style.position, Position::Absolute | Position::Fixed)
}

/// Only fragment a flex/grid stack whose in-flow children form separate
/// successive rows. A break inside a side-by-side or reordered layout
/// could otherwise move only part of a row to the next column.
fn linear_stack(b: &LayoutBox) -> bool {
    if b.children.len() < 2 || !b.lines.is_empty() || b.style.writing_mode.is_vertical() {
        return false;
    }
    let mut bottom = f32::NEG_INFINITY;
    for child in &b.children {
        let r = child.dimensions.border_box();
        if out_of_flow(child) || r.height <= 0.0 || r.y < bottom {
            return false;
        }
        bottom = r.y + r.height;
    }
    true
}

/// A box that is moved whole, never cut.
fn monolithic(b: &LayoutBox) -> bool {
    let s = &b.style;
    b.kind == BoxKind::InlineBlock
        || (b.kind == BoxKind::Block
            && (s.display.is_table()
                || s.display.is_table_internal()
                || ((s.is_grid_layout()
                    || matches!(s.display, Display::Flex | Display::InlineFlex))
                    && !linear_stack(b))))
        || s.overflow_x != Overflow::Visible
        || s.overflow_y != Overflow::Visible
        || s.is_multicol()
        || s.has_transform()
        || !s.filter.is_empty()
        || !s.backdrop_filter.is_empty()
        || s.perspective.is_some()
        || s.has_layout_containment()
        || s.will_change_containing_block()
        || s.float != Float::None
        || out_of_flow(b)
        || (b.children.is_empty() && b.lines.is_empty())
}

fn splittable(b: &LayoutBox, depth: usize) -> bool {
    depth < MAX_FRAG_DEPTH && !monolithic(b)
}

/// Break opportunities among the lines and in-flow children of one box (and below). Returns
/// whether the content ends with a forced and / or avoided break after it (a `break-after` on
/// the last child, or in its subtree under its `break-inside`), so that the next sibling
/// outside the box starts a new column or avoids a break.
#[allow(clippy::too_many_arguments)]
fn collect(
    lines: &[LineBox],
    children: &[LayoutBox],
    depth: usize,
    top: f32,
    acc: &mut Collect,
    avoid_inside: bool,
    (orphans, widows): (usize, usize),
) -> (bool, bool) {
    let block = if lines.len() > 1 {
        let id = acc.line_blocks;
        acc.line_blocks += 1;
        Some(id)
    } else {
        None
    };
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            let line = block.map(|block| LineRule {
                block,
                line: i,
                total: lines.len(),
                orphans,
                widows,
            });
            // `avoid_inside` still wins over a line rule only in the sense that both ask to
            // avoid the break; the line rule keeps its own dynamic check.
            acc.candidate(l.rect.y, top, false, avoid_inside, line);
        }
        acc.leaf(l.rect.y + l.rect.height);
    }
    let mut seen = 0usize;
    let mut forced_after = false;
    let mut avoid_after = false;
    for c in children {
        let bb = c.dimensions.border_box();
        if out_of_flow(c) {
            continue;
        }
        if c.style.float != Float::None {
            let m = c.dimensions.margin_box();
            acc.floats.push((finite(m.y), finite(m.y + m.height)));
            continue;
        }
        let before_forced = forces_column(c.style.break_before);
        let before_avoid = avoids_column(c.style.break_before);
        if seen > 0 || before_forced || before_avoid {
            acc.candidate(
                bb.y,
                top,
                before_forced || forced_after,
                avoid_inside || before_avoid || avoid_after,
                None,
            );
        }
        seen += 1;
        let (inside_forced, inside_avoid) = if splittable(c, depth + 1) {
            collect(
                &c.lines,
                &c.children,
                depth + 1,
                top,
                acc,
                avoid_inside || avoids_inside(c.style.break_inside),
                (c.style.orphans as usize, c.style.widows as usize),
            )
        } else {
            acc.leaf(bb.y + bb.height);
            (false, false)
        };
        forced_after = forces_column(c.style.break_after) || inside_forced;
        avoid_after = avoids_column(c.style.break_after) || inside_avoid;
    }
    (forced_after, avoid_after)
}

/// Whether a line break candidate satisfies its block's `orphans` and `widows` given the line
/// of the last break in the same block (0 if the block has not been broken yet).
fn line_allowed(c: &Candidate, last_line: &[usize]) -> bool {
    let Some(r) = c.line else {
        return true;
    };
    let prev = last_line.get(r.block).copied().unwrap_or(0);
    let before = r.line.saturating_sub(prev);
    let after = r.total.saturating_sub(r.line);
    before >= r.orphans && (prev == 0 || before >= r.widows) && after >= r.widows
}

/// The column starts for columns of at most `height`, filled in order: the first is `top`, each
/// following one is the last break opportunity such that the content before it fits, or, when
/// not even one block fits, the first one (that content overflows). Also the tallest column's
/// content height.
struct Fill {
    breaks: Vec<f32>,
    /// Content bottom of every column.
    extent: f32,
    /// Whether every forced break before the end of the content was taken.
    forced_ok: bool,
    /// Whether no avoided opportunity was taken.
    avoid_ok: bool,
}

fn fill(
    cands: &[Candidate],
    top: f32,
    bottom: f32,
    height: f32,
    max_cols: usize,
    line_blocks: usize,
) -> Fill {
    // The first forced candidate at or after each index (`cands.len()` when none) and the
    // last non-avoided candidate at or before each index (`usize::MAX` when none), built
    // once so a column step does not rescan statically avoided candidates.
    let mut next_forced = vec![cands.len(); cands.len() + 1];
    for i in (0..cands.len()).rev() {
        next_forced[i] = if cands[i].forced {
            i
        } else {
            next_forced[i + 1]
        };
    }
    let mut last_clean = vec![usize::MAX; cands.len()];
    let mut clean = usize::MAX;
    for i in 0..cands.len() {
        if !cands[i].avoid {
            clean = i;
        }
        last_clean[i] = clean;
    }
    // The line index of the last break taken in each block's line list.
    let mut last_line = vec![0usize; line_blocks];
    let mut breaks = vec![top];
    let mut extent = 0.0f32;
    let mut forced_ok = true;
    let mut avoid_ok = true;
    let mut s = top;
    loop {
        let rest = bottom - s;
        let next = cands.partition_point(|c| c.top <= s + EPS);
        let forced = (next_forced[next] < cands.len()).then_some(next_forced[next]);
        if breaks.len() >= max_cols {
            // No more columns: content stays in the last one, and a forced break past the
            // cap could not be taken.
            if forced.is_some() {
                forced_ok = false;
            }
            extent = extent.max(rest);
            break;
        }
        if next >= cands.len() {
            extent = extent.max(rest);
            break;
        }
        // A forced break must be taken even when the content fits in one column.
        if forced.is_none() && rest <= height + EPS {
            extent = extent.max(rest);
            break;
        }
        let last = forced.unwrap_or(cands.len() - 1);
        let fits = cands[next..=last].partition_point(|c| c.prev_bottom <= s + height + EPS);
        let pick = if fits == 0 {
            next
        } else {
            let fit_end = next + fits - 1;
            // Prefer the latest non-avoided opportunity that fits and satisfies the line
            // rules; break at an avoided or rule-violating one only when none fits.
            let mut pick = fit_end;
            let mut k = last_clean[fit_end];
            while k != usize::MAX && k >= next {
                if line_allowed(&cands[k], &last_line) {
                    pick = k;
                    break;
                }
                if k == 0 {
                    break;
                }
                k = last_clean[k - 1];
            }
            pick
        };
        let allowed = !cands[pick].avoid && line_allowed(&cands[pick], &last_line);
        avoid_ok &= allowed;
        if let Some(r) = cands[pick].line {
            last_line[r.block] = r.line;
        }
        extent = extent.max(cands[pick].prev_bottom - s);
        s = cands[pick].top;
        breaks.push(s);
    }
    Fill {
        breaks,
        extent: non_negative(finite(extent)),
        forced_ok,
        avoid_ok,
    }
}

/// Chooses the column starts and the column height.
fn plan(
    input: &Input,
    fill_mode: ColumnFill,
    cands: &[Candidate],
    line_blocks: usize,
) -> (Vec<f32>, f32) {
    let fill_mode = if input.always_balance {
        ColumnFill::Balance
    } else {
        fill_mode
    };
    let total = non_negative(input.bottom - input.top);
    let n = input.columns.count.max(1);
    // Forced breaks require at least one column per segment; more than `column-count` overflows
    // into additional columns (up to `MAX_COLUMNS`).
    let forced = cands.iter().filter(|c| c.forced).count().saturating_add(1);
    let limit = n.max(forced).min(MAX_COLUMNS);
    // One more column lets `fill` report that the content does not fit in `limit`.
    let fill_limit = limit.saturating_add(1).min(MAX_COLUMNS);
    if let ColumnFill::Auto = fill_mode {
        // With no definite height the columns are filled sequentially with no limit: only
        // forced breaks start a new column, and the tallest column sets the height.
        let h = input.height.unwrap_or(f32::INFINITY);
        let f = fill(cands, input.top, input.bottom, h, MAX_COLUMNS, line_blocks);
        return (f.breaks, input.height.unwrap_or(f.extent));
    }
    // Balance: the smallest height whose columns fit in `limit` columns without overflowing,
    // with every forced break taken and no avoided break.
    let fits = |h: f32| {
        let f = fill(cands, input.top, input.bottom, h, fill_limit, line_blocks);
        (f.breaks.len() <= limit && f.forced_ok && f.avoid_ok && f.extent <= h + EPS).then_some(f)
    };
    let upper = input.height.map_or(total, |h| h.min(total));
    if input.height.is_some() && fits(upper).is_none() {
        // Does not fit even at the definite height: sequential fill with overflow columns.
        let h = input.height.unwrap_or(upper);
        let f = fill(cands, input.top, input.bottom, h, MAX_COLUMNS, line_blocks);
        return (f.breaks, h);
    }
    let (mut lo, mut hi) = (0.0f32, upper);
    for _ in 0..BALANCE_STEPS {
        if hi - lo <= EPS {
            break;
        }
        let mid = (lo + hi) / 2.0;
        if fits(mid).is_some() {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let f =
        fits(hi).unwrap_or_else(|| fill(cands, input.top, input.bottom, hi, limit, line_blocks));
    let height = input.height.unwrap_or(f.extent);
    (f.breaks, height)
}

/// The column of a block or line starting at `y`.
fn column_of(breaks: &[f32], y: f32) -> usize {
    breaks
        .partition_point(|b| *b <= y + EPS)
        .saturating_sub(1)
        .min(breaks.len().saturating_sub(1))
}

/// Cuts `b` at the column starts: one fragment per column with content in it, in order.
fn split(b: LayoutBox, breaks: &[f32], depth: usize) -> Vec<(usize, LayoutBox)> {
    if !splittable(&b, depth) {
        return vec![(column_of(breaks, b.dimensions.border_box().y), b)];
    }
    let LayoutBox {
        kind,
        node,
        order,
        style,
        dimensions,
        children,
        lines,
        mut marker,
        replaced,
        tracks,
    } = b;
    type Group = (Vec<LineBox>, Vec<LayoutBox>);
    let mut groups: BTreeMap<usize, Group> = BTreeMap::new();
    for l in lines {
        groups
            .entry(column_of(breaks, l.rect.y))
            .or_default()
            .0
            .push(l);
    }
    for c in children {
        if c.style.float == Float::None && !out_of_flow(&c) && splittable(&c, depth + 1) {
            for (col, f) in split(c, breaks, depth + 1) {
                groups.entry(col).or_default().1.push(f);
            }
        } else {
            let col = column_of(breaks, c.dimensions.border_box().y);
            groups.entry(col).or_default().1.push(c);
        }
    }
    let whole = dimensions.border_box();
    let total = groups.len();
    let mut out = Vec::with_capacity(total);
    if total == 0 {
        let col = column_of(breaks, whole.y);
        out.push((
            col,
            LayoutBox {
                kind,
                node,
                order,
                style,
                dimensions,
                children: Children::default(),
                lines: Default::default(),
                marker,
                replaced,
                tracks,
            },
        ));
        return out;
    }
    let last_key = groups.keys().next_back().copied().unwrap_or(0);
    for (i, (col, (lines, children))) in groups.into_iter().enumerate() {
        let (first, last) = (i == 0, col == last_key);
        let mut f = LayoutBox {
            kind,
            node,
            order,
            style: style.clone(),
            dimensions,
            children: children.into(),
            lines: lines.into(),
            marker: if first { marker.take() } else { None },
            replaced: if first { replaced.clone() } else { None },
            tracks: if first { tracks.clone() } else { None },
        };
        if total > 1 {
            let bottom = if last {
                whole.y + whole.height
            } else {
                breaks
                    .get(col + 1)
                    .copied()
                    .unwrap_or(whole.y + whole.height)
            };
            slice_box(&mut f, first, last, breaks[col], bottom);
        }
        out.push((col, f));
    }
    out
}

/// Makes `f` the fragment of a box that continues in the previous (`!first`) and / or the next
/// (`!last`) column: the cut sides lose margin, border, padding and rounded corners, and the box
/// ends at `bottom` (and starts at the column start `top` when it is not the first fragment).
fn slice_box(f: &mut LayoutBox, first: bool, last: bool, top: f32, bottom: f32) {
    let d = &mut f.dimensions;
    let s = &mut f.style;
    if !first {
        d.margin.top = 0.0;
        d.border.top = 0.0;
        d.padding.top = 0.0;
        s.border_width.top = 0.0;
        s.border_radius.top_left = BorderRadius::ZERO.top_left;
        s.border_radius.top_right = BorderRadius::ZERO.top_right;
        d.content.y = finite(top);
    }
    if !last {
        d.margin.bottom = 0.0;
        d.border.bottom = 0.0;
        d.padding.bottom = 0.0;
        s.border_width.bottom = 0.0;
        s.border_radius.bottom_left = BorderRadius::ZERO.bottom_left;
        s.border_radius.bottom_right = BorderRadius::ZERO.bottom_right;
    }
    d.content.height = non_negative(finite(
        bottom - d.border.bottom - d.padding.bottom - d.content.y,
    ));
}

/// An anonymous box over `rect` that clips its content vertically.
fn column_box(rect: Rect, children: Vec<LayoutBox>, lines: Vec<LineBox>) -> LayoutBox {
    let mut style = lode_css::SharedStyle::default();
    style.display = Display::Block;
    style.overflow_y = Overflow::Hidden;
    LayoutBox {
        kind: BoxKind::AnonymousBlock,
        node: None,
        order: Default::default(),
        style,
        dimensions: Dimensions {
            content: rect,
            ..Dimensions::default()
        },
        children: children.into(),
        lines: lines.into(),
        marker: None,
        replaced: None,
        tracks: None,
    }
}

/// The column rule between two columns: a box whose only visible part is a left border.
/// The gap decoration lists are not assigned to individual gaps yet: painting uses the first
/// value of each `column-rule-*` list.
fn rule_box(style: &ComputedStyle, x: f32, y: f32, height: f32) -> LayoutBox {
    let w = style
        .column_rule_width
        .first_value()
        .copied()
        .unwrap_or(0.0);
    let mut s = lode_css::SharedStyle::default();
    s.display = Display::Block;
    s.border_width.left = w;
    s.border_style.left = style
        .column_rule_style
        .first_value()
        .copied()
        .unwrap_or(BorderStyle::None);
    s.border_color.left = style
        .column_rule_color
        .first_value()
        .copied()
        .unwrap_or(Color::BLACK);
    LayoutBox {
        kind: BoxKind::AnonymousBlock,
        node: None,
        order: Default::default(),
        style: s,
        dimensions: Dimensions {
            content: Rect {
                x: finite(x + w),
                y: finite(y),
                width: 0.0,
                height: non_negative(finite(height)),
            },
            border: EdgeSizes {
                left: w,
                ..EdgeSizes::default()
            },
            ..Dimensions::default()
        },
        children: Children::default(),
        lines: Default::default(),
        marker: None,
        replaced: None,
        tracks: None,
    }
}

/// Distributes the single-column content of a container over its columns.
pub(crate) fn layout_columns(style: &ComputedStyle, mut input: Input) -> Output {
    let mut acc = Collect {
        last_bottom: input.top,
        ..Collect::default()
    };
    collect(
        &input.lines,
        &input.children,
        0,
        input.top,
        &mut acc,
        false,
        (style.orphans as usize, style.widows as usize),
    );
    acc.hold_floats(input.height);
    acc.trim_end();
    // Floats can reach below the in-flow content.
    input.bottom = input.bottom.max(acc.last_bottom);
    let (breaks, height) = plan(&input, style.column_fill, &acc.cands, acc.line_blocks);
    let height = non_negative(finite(height));
    let stride = finite(input.columns.width + input.gap);

    let mut cols: BTreeMap<usize, (Vec<LayoutBox>, Vec<LineBox>)> = BTreeMap::new();
    for l in input.lines {
        cols.entry(column_of(&breaks, l.rect.y))
            .or_default()
            .1
            .push(l);
    }
    for c in input.children {
        if c.style.float == Float::None && !out_of_flow(&c) && splittable(&c, 1) {
            for (col, f) in split(c, &breaks, 1) {
                cols.entry(col).or_default().0.push(f);
            }
        } else {
            let col = column_of(&breaks, c.dimensions.border_box().y);
            cols.entry(col).or_default().0.push(c);
        }
    }

    let mut wrappers = Vec::with_capacity(cols.len());
    let mut used = Vec::with_capacity(cols.len());
    for (col, (children, lines)) in cols {
        let start = breaks.get(col).copied().unwrap_or(input.top);
        // Built where the slice is in the single column, then moved into its column.
        let mut w = column_box(
            Rect {
                x: input.x,
                y: start,
                width: input.columns.width,
                height,
            },
            children,
            lines,
        );
        translate(
            &mut w,
            finite(col as f32 * stride),
            finite(input.top - start),
        );
        wrappers.push(w);
        used.push(col);
    }
    let mut out = wrappers;
    let rule_width = style
        .column_rule_width
        .first_value()
        .copied()
        .unwrap_or(0.0);
    let rule_style = style
        .column_rule_style
        .first_value()
        .copied()
        .unwrap_or(BorderStyle::None);
    if rule_width > 0.0 && rule_style.paints() {
        for pair in used.windows(2) {
            if pair[1] != pair[0] + 1 {
                continue;
            }
            let left_edge = input.x + pair[0] as f32 * stride + input.columns.width;
            let x = left_edge + (input.gap - rule_width) / 2.0;
            out.push(rule_box(style, x, input.top, height));
        }
    }
    Output {
        children: out,
        height,
    }
}
