//! Inline layout: line breaking and line box construction for one inline
//! formatting context (CSS 2.1 §9.4.2, §10.8; CSS Text 3 §5).
//!
//! - Each paragraph (text between forced breaks) is split at the UAX #14 break
//!   opportunities that `white-space` allows. Within one run the run's own
//!   policy applies; at a boundary between two runs a break is allowed when
//!   either side allows wrapping (an approximation of "the nearest common
//!   ancestor decides").
//! - Every segment is shaped per run separately, so ligatures across run boundaries and
//!   kerning across break opportunities are lost. Text of two elements with the same font and
//!   nothing between them is kerned where they meet (`kern_seams`).
//! - Lines are filled greedily against the available width. A segment that does
//!   not fit on an empty line is placed alone and overflows. Collapsible spaces
//!   at the end of a line are removed and do not count towards fitting.
//! - `text-wrap: balance` and `text-wrap: pretty` (CSS Text 4 §5.5, §5.2) fill the
//!   block in bounded trials (see [`choose_breaks`]). Stable keeps the forward greedy path.
//! - A float among the content (CSS 2.1 §9.5.1) is laid out before the lines and placed when its
//!   marker is met: beside the line being built when it fits there with what is before it, else
//!   below that line with the floats after it (see [`InlineContext::meet_floats`]).
//! - Vertical metrics use the half-leading model: every fragment contributes its
//!   font's ascent and descent plus half the leading of its `line-height`, and so
//!   does the block's strut.
//! - `vertical-align` (CSS 2.1 §10.8.1) positions each inline element and each atomic inline
//!   relative to its parent's baseline: `sub` lowers by 0.2em and `super` raises by 0.34em of the
//!   parent's font size (fixed factors, no font subscript metrics); `middle` puts the vertical
//!   midpoint of the box (leading included) at the parent's baseline plus half its x-height, with
//!   the x-height of the parent's font (the same as its `ex` unit); `text-top` / `text-bottom` align
//!   the box's content area (font ascent / descent, the margin box of an atomic inline) with the
//!   parent's; a `<length>` raises and a `<percentage>` raises by that part of the element's own
//!   used `line-height`. Descendants keep their offsets relative to the element, so nested
//!   elements add up. `top` / `bottom` (the element with everything in it) are resolved last:
//!   the line box first fits all other boxes, then grows to the tallest top / bottom aligned
//!   box (the extra is added below the baseline), and those boxes are placed against the line
//!   box's top / bottom edge. A nested top / bottom element is aligned on its own, not with its
//!   ancestor. An element with an `Open` item contributes its own `line-height` box (font
//!   ascent and descent plus half-leading) to the line even when nothing is in it (CSS 2.1
//!   §10.8.1), when the line has other content; box generation gives an empty element an `Open`
//!   when its `line-height` or `font-size` differs from its parent's. An element with
//!   `vertical-align` always gets `Open` / `Close` items.
//! - `position: relative` (CSS 2.1 §9.4.3) on inline elements and atomic inlines: an element with
//!   an offset gets `Open` / `Close` items; when a line is finished its text fragments, inline box
//!   fragments and atomics are moved by the sum of the offsets of the open elements (and the
//!   atomic's own). The line box, the pen and the siblings are unchanged.
//! - `text-align` shifts each line; overflowing lines are start-aligned. `justify` (CSS Text 3
//!   §6.4) adds the line's free space equally to its justification opportunities by widening
//!   glyph advances, so painting and inline element backgrounds follow without extra work. It
//!   applies to lines that end in a soft wrap only: the last line of a block and lines before a
//!   forced break use `text-align-last` (`auto`: `justify` becomes start). Lines without
//!   opportunities or without free space, and hanging trailing spaces, are left alone.
//!   `text-justify` chooses the opportunities: `inter-word` (and `auto`) widens word separators
//!   (U+0020 and U+00A0, including preserved spaces of `pre-wrap`); `inter-character` adds
//!   the space between grapheme clusters (the shaper's clusters, so never inside a combining
//!   cluster or a ligature) and across inline element boundaries; `none` turns justification
//!   off (the line stays at the start).
//! - Adjacent pieces from the same inline item on one line are merged into one
//!   fragment.
//! - Inline elements with their own box (background, border, horizontal padding or margin; see
//!   [`crate::box_gen`]) are bracketed by `Open` / `Close` items. Their start and end edges (the
//!   sum of padding, border and margin on that side) are zero-text pieces in the line: they take
//!   width, count when fitting, and stick to the text next to them (a start edge to the following
//!   text, an end edge to the preceding one), so a break never separates an edge from its content.
//!   When the element is split over lines, the start edge exists on the first fragment only and the
//!   end edge on the last (`box-decoration-break: slice`). With `box-decoration-break: clone`
//!   every fragment gets both edges (and both margins), and a soft break reserves the end edges
//!   of the elements it ends, so the line breaks where both fit. A start edge left dangling at
//!   the end of a line still moves to the next one (no empty fragment is made for it). Every
//!   line gets one [`InlineBoxFragment`] per element with a background or border that is open on
//!   it (outer first), spanning from the start edge (or the line start) to the end edge (or the
//!   line end). An inline element without any content has a fragment too, without a width: it
//!   draws and catches nothing ([`InlineBoxFragment::silent`]) and only tells where the element
//!   is. A line with nothing but such elements is no line and has no height. Deviations for `clone`: `overflow-wrap` does not count the clone edges when it
//!   breaks a word, `text-overflow` cuts fragments like `slice`, and a bidi paragraph slices
//!   the box instead (the edges would have to follow the visual order of the content).
//!   Vertically it covers the element's own font ascent and descent around the baseline plus
//!   vertical padding and border; none of that changes the line height (CSS 2.1 §10.6.1), and an
//!   element's own font or `line-height` does not enlarge the line either. Deviations:
//!   `border-radius` is ignored on inline fragments (they stay rectangular). At most
//!   [`MAX_INLINE_BOX_FRAGMENTS`] fragments exist per layout pass; beyond that elements paint no
//!   box (background, border, outline), their text is unaffected.
//! - `::first-line` (see [`crate::first_line`]): when the block has a first-line style, the first
//!   line is found first. The paragraphs are processed with the first-line styles of the items
//!   ([`crate::whitespace::Styling::probe`]), laid out until the first line is finished, and the
//!   end of that line is taken back to a source position (item, byte). Then the paragraphs are
//!   processed again with the first-line styles up to that position only, and the paragraph is
//!   ended there, so the first line is laid out with the first-line styles and the rest with
//!   the normal ones. A first-line styled item or element is referred to as `items.len() +
//!   index` in runs, marks and pieces (see [`InlineContext::real`]). The strut of the first line
//!   is that of the first-line style (its `font-size` and `line-height`), and its
//!   `background-color` is painted as an inline box around the content of the line. The first
//!   line is justified like any soft-wrapped line.
//! - Floats (CSS 2.1 §9.5): the range of a line is the content box minus the margin boxes of the
//!   left and right floats of the block formatting context that intersect the line's vertical
//!   extent, taken from the line's top edge and the height of its strut (the line's real height
//!   is known only once its content is placed; a line that turns out taller keeps the range of
//!   the estimate). `text-indent`, `text-align`, justification and bidi reordering work within
//!   that range. When the first unbreakable piece of a line does not fit beside the floats, the
//!   line moves down to the next float bottom and tries again, until it fits or no float is
//!   beside it (at most once per float). Emergency breaks of a long word size the following
//!   lines by the range at the top of each, estimated with the strut height.
//! - `initial-letter` drop caps (CSS Inline Layout 3 §7.5.3, §7.6.1) on `::first-letter`: the
//!   letter's font size is chosen so its cap height is `(size - 1)` line heights plus the cap
//!   height of the surrounding text (the used font size is capped at `MAX_FONT_SIZE`). Its
//!   fragments are left out of the line's height and placed by their alphabetic alignment: a
//!   cap whose size is at least its sink matches the first line's baseline and shifts down
//!   `sink - 1` line heights, while one whose size is less than its sink matches the
//!   surrounding text's cap line; a cap whose top would rise above the block's content edge
//!   pushes the line and what follows down. The cap aligns to the first line's actual baseline
//!   (so a ruby annotation that raises it moves the cap too), while the sink shift and the
//!   font sizing use the containing block's line height (CSS Inline Layout 3 §7.5.3, §7.6.1).
//!   In vertical writing modes the cap spans and excludes columns along the block axis. A
//!   synthetic left float (local to the inline formatting context, counting towards
//!   [`crate::block::MAX_FLOATS`]) wraps the following lines beside it. Done for a
//!   left-to-right line without bidi text and with alphabetic alignment only
//!   (`initial-letter-align` is not supported); a `::first-letter` box's padding, border or
//!   background stays on the line.
//! - Atomic inlines (`inline-block`, CSS 2.1 §10.3.9, §10.6.6, §10.8.1) are laid
//!   out before line breaking: the used width is the specified width or
//!   shrink-to-fit `min(max(min-content, available), max-content)` (available =
//!   the line width minus the box's margins, borders and padding), clamped by
//!   `min-width` / `max-width`; the contents are laid out as a block formatting
//!   context. Each is one unbreakable piece as wide as its margin box, with a
//!   soft wrap opportunity before and after it where the surrounding
//!   `white-space` allows wrapping (CSS Text 3 §5.1). Its baseline is the
//!   baseline of its last line box, or its bottom margin edge when it has none;
//!   it is aligned on the line's baseline and the line box grows to contain its
//!   margin box. Its margins never collapse. Once the line is placed, the box
//!   is moved into position, so a box nested `d` inline-blocks deep is moved
//!   `d` times (at most [`crate::MAX_DEPTH`]).

use std::collections::HashMap;
use std::ops::Range;

use lode_css::{
    ComputedStyle, Direction, FontFeatureSetting, LengthPercentage, LineBreak, LineHeight,
    MAX_FONT_SIZE, OverflowWrap, RubyAlign, TabSize, TextAlign, TextAlignLast, TextAutospace,
    TextCombineUpright, TextDecoration, TextDecorationSkipInk, TextDecorationThickness,
    TextJustify, TextSpacingTrim, TextUnderlineOffset, VerticalAlign, WordBreak,
};
use lode_text::{EmojiVariant, FontId, ShapedGlyph};

use crate::bidi::{self, MAX_BIDI_RUNS_PER_LINE, ParaBidi};
use crate::block::{
    BlockLayout, BlockResult, CollapsedMargin, ContainingBlock, FloatRect, Floats, Flow,
    InitialExclusion, LineFloat, PendingAbs, clamp_size, horizontal_edges, relative_offset,
    resolve_lp, resolve_margin, width_sizes,
};
use crate::box_gen::FirstLine;
use crate::box_gen::{AtomicItem, InlineItem, OpenItem};
use crate::cache::ShapeKey;
use crate::ellipsis::{Ellipsis, apply_ellipsis};
use crate::text_system::{
    MAX_COORD, TextSystem, emoji_code, emoji_variant, finite, non_negative, seam_kern, select_font,
    shape_spaced, used_font_size,
};
use crate::whitespace::{
    OBJECT_REPLACEMENT, Paragraph, Run, SMALL_CAPS_SCALE, Styling, process_with_trim,
};
use crate::{
    AtomicInline, DecorationKind, DecorationLine, EdgeSizes, InlineBoxFragment, LayoutBox,
    LayoutCache, LineBox, Point, Rect, TextFragment, translate,
};

/// Largest `text-decoration-thickness` kept, px.
/// Inline box fragments (one per line per open element with a background, border or outline)
/// a layout pass creates. A line inside `d` nested such elements gets `d` of them, so many
/// lines in deep nesting multiply (a fuzz input with 150 nested bordered spans over thousands of
/// lines cost seconds here and in paint). Past the cap an element paints no box (its text still
/// lays out and paints); real pages need a few thousand at most.
pub(crate) const MAX_INLINE_BOX_FRAGMENTS: usize = 100_000;

/// Largest text run combined into one em by `text-combine-upright: all`, in bytes; a longer run
/// stays uncombined (documented in `docs/SECURITY_MODEL.md`).
const MAX_COMBINED_UPRIGHT_BYTES: usize = 256;

const MAX_DECORATION_THICKNESS: f32 = 1000.0;

/// Largest distance `text-underline-offset` moves an underline from its base position, px (both ways).
const MAX_UNDERLINE_OFFSET: f32 = 1000.0;

/// Most glyphs of one fragment whose ink is measured for its decoration lines
/// (`text-decoration-skip-ink`); a line is drawn over the ink of the glyphs after them, so a
/// huge fragment bounds the work it costs.
const MAX_INK_GLYPHS: usize = 4096;

/// Most gaps one decoration line gets from the ink crossing it; glyphs after them do not
/// interrupt it further, so a line never turns into many more display items than this.
const MAX_INK_GAPS: usize = 256;

/// What is left of a line between two gaps is not drawn up to this width, px: painting would
/// widen it to a whole pixel.
const MAX_INK_SLIVER: f32 = 0.75;

/// The widest margin a gap has on each side of the ink, px.
const MAX_INK_MARGIN: f32 = 13.0;

/// Per inline layout, including misses. A full table still measures uncached glyphs.
const MAX_INK_ENTRIES: usize = 256;

/// Tolerance when testing whether content fits on a line.
const FIT_EPSILON: f32 = 1e-3;

/// Bisection steps of `text-wrap: balance`: the balanced width is found to within 1/4096 of the
/// block's width.
const BALANCE_STEPS: usize = 12;

/// Break opportunities of the line before the last that `text-wrap: pretty` tries to break at: a
/// last line that is still shorter than a quarter of the line width after moving the word at the
/// nearest one takes the word before it too.
const PRETTY_STEPS: usize = 4;

/// Lines of an inline formatting context laid out in the content box starting
/// at (`x`, `y`) with `width` available (the `(x, y, width)` tuple), with `text-overflow:
/// ellipsis` when `ellipsis`. Kept out of line so its locals do not
/// grow the frames of the recursive block layout. Only the atomic inlines are laid out here (the
/// recursion into nested boxes); the lines are made by [`layout_lines`], whose large context
/// would otherwise sit on the stack once per nesting level.
#[inline(never)]
pub(crate) fn layout_inline<'b, T: TextSystem>(
    (items, floats): (&'b [InlineItem], &[LineFloat]),
    block_style: &ComputedStyle,
    first_line: Option<&FirstLine>,
    ellipsis: bool,
    engine: &BlockLayout<'_, T>,
    (x, y, width): (f32, f32, f32),
    cb_height: Option<f32>,
) -> Box<InlineFlow<'b>> {
    let width = non_negative(width);
    let mut escaped = Vec::new();
    let atomics = layout_atomics(engine, items, width, cb_height, &mut escaped);
    make_lines(
        (items, block_style, first_line),
        ellipsis,
        engine,
        (x, y, width),
        cb_height,
        (atomics, escaped),
        floats,
    )
}

/// What [`layout_inline`] made.
pub(crate) struct InlineFlow<'b> {
    pub lines: Vec<LineBox>,
    pub statics: InlineStatics,
    /// The out-of-flow boxes in the atomic inlines that wait for a containing block outside.
    pub escaped: Vec<Escaped<'b>>,
    /// Where the floats of the content are, in their order.
    pub floats: Vec<Option<FloatRect>>,
    /// The drop cap exclusion areas created by the content (CSS Inline Layout 3 §7.9), to add to
    /// the block formatting context so they also shorten the following blocks.
    pub initials: Vec<InitialExclusion>,
}

/// Takes the out-of-flow boxes that nothing in the atomic inline `item` contains.
#[inline(never)]
fn keep_escaped<'b>(item: usize, r: &mut BlockResult<'b>, escaped: &mut Vec<Escaped<'b>>) {
    escaped.extend(r.abs.drain(..).map(|abs| Escaped {
        item,
        abs,
        containing: None,
    }));
}

/// The part of [`layout_inline`] after the recursion.
#[inline(never)]
fn make_lines<'b, T: TextSystem>(
    text: (&[InlineItem], &ComputedStyle, Option<&FirstLine>),
    ellipsis: bool,
    engine: &BlockLayout<'_, T>,
    (x, y, width): (f32, f32, f32),
    cb_height: Option<f32>,
    (atomics, mut escaped): (Vec<Option<Box<PlacedAtomic>>>, Vec<Escaped<'b>>),
    line_floats: &[LineFloat],
) -> Box<InlineFlow<'b>> {
    let (lines, statics, floats, initials) = layout_lines(
        text,
        ellipsis,
        engine,
        (x, y, width),
        cb_height,
        (atomics, !escaped.is_empty()),
        line_floats,
    );
    let mut moved = statics.atomics.clone();
    moved.sort_unstable_by_key(|m| m.item);
    for e in &mut escaped {
        let at = moved
            .binary_search_by_key(&e.item, |m| m.item)
            .ok()
            .map(|i| moved[i]);
        let (dx, dy) = at.map_or((x, y), |p| (p.dx, p.dy));
        e.abs.shift(dx, dy);
        e.containing = at.and_then(|p| p.containing);
    }
    Box::new(InlineFlow {
        lines,
        statics,
        escaped,
        floats,
        initials,
    })
}

/// The lines of [`layout_inline`] around the laid-out `atomics`.
#[inline(never)]
fn layout_lines<T: TextSystem>(
    (items, block_style, first_line): (&[InlineItem], &ComputedStyle, Option<&FirstLine>),
    ellipsis: bool,
    engine: &BlockLayout<'_, T>,
    (x, y, width): (f32, f32, f32),
    cb_height: Option<f32>,
    // Whether out-of-flow boxes in the atomics wait for a containing block outside them.
    (atomics, escaped): (Vec<Option<Box<PlacedAtomic>>>, bool),
    line_floats: &[LineFloat],
) -> (
    Vec<LineBox>,
    InlineStatics,
    Vec<Option<FloatRect>>,
    Vec<InitialExclusion>,
) {
    // A first-line style matters only when an item has a style of its own for the first line.
    let first_line = first_line.filter(|_| {
        items.iter().any(|i| match i {
            InlineItem::Text { first_line, .. } => first_line.is_some(),
            InlineItem::Open(o) => o.first_line.is_some(),
            _ => false,
        })
    });
    // The floats of the block formatting context the lines are in (empty without any).
    let floats = engine.floats.borrow().clone();
    let track = escaped
        || items
            .iter()
            .any(|i| matches!(i, InlineItem::Open(o) if o.abs.is_some()));
    let make = |atomics, probe| {
        let mut cx = InlineContext {
            items,
            text: engine.text,
            ink: InkCache::new(engine.text),
            cache: engine.cache,
            atomics,
            fonts: vec![None; items.len() * 2],
            features: vec![None; items.len() * 2],
            spare: Vec::new(),
            line_spare: Vec::new(),
            run_spare: Vec::new(),
            joined_spare: Vec::new(),
            align_spare: AlignBuffers::default(),
            para_tabs: true,
            space_runs: Vec::new(),
            shaping_open: Vec::new(),
            open: Vec::new(),
            carry: Vec::new(),
            strut: vertical_metrics(engine.text, block_style),
            line_height_quirk: engine.doc.line_height_quirk(),
            first_strut: first_line.map(|f| vertical_metrics(engine.text, &f.style)),
            first_line,
            probe,
            measuring: false,
            last_content_width: 0.,
            cut: None,
            ellipsis: ellipsis.then_some(block_style),
            align: block_style.text_align.of_text(),
            align_last: block_style.text_align_last,
            justify: block_style.text_justify,
            block: block_style,
            rtl: block_style.direction == Direction::Rtl,
            bidi: None,
            open_levels: vec![0; items.len() * 2],
            x,
            y,
            block_top: y,
            width,
            cb_height,
            indent: resolve_indent(&block_style.text_indent, width),
            indent_hanging: block_style.text_indent_hanging,
            indent_each_line: block_style.text_indent_each_line,
            para_after_break: false,
            forced_end: false,
            line_break: false,
            line_first_of_para: true,
            lines: Vec::new(),
            box_budget: &engine.inline_box_budget,
            range: (x, finite(x + width)),
            line_ext: 0.0,
            floats: floats.clone(),
            initials: Vec::new(),
            initial_cap: None,
            line_floats,
            float_line: vec![None; line_floats.len()],
            placed: vec![None; line_floats.len()],
            waiting: Vec::new(),
            cap: None,
            past_break: false,
            cleared: 0.0,
            overfull: false,
            abort_after: usize::MAX,
            force_break: None,
            last_break: None,
            statics: Vec::new(),
            moved: Vec::new(),
            cbs: Vec::new(),
            cb_index: Default::default(),
            track,
            next_edges: Vec::new(),
            vertical: engine.vertical_mode.get(),
        };
        cx.refresh_range();
        cx
    };
    let mut atomics = atomics;
    let mut styling = Styling::default();
    if first_line.is_some() {
        let Some((probed, until)) =
            probe_first_line(&make, items, engine, block_style.white_space_trim, || {
                std::mem::take(&mut atomics)
            })
        else {
            let mut cx = make(Vec::new(), false);
            cx.place_rest();
            return (Vec::new(), InlineStatics::default(), cx.placed, Vec::new());
        };
        atomics = probed;
        styling = until;
    }
    let paragraphs = process_with_trim(items, engine.doc, styling, block_style.white_space_trim);
    if paragraphs.is_empty() {
        let mut cx = make(Vec::new(), false);
        cx.place_rest();
        return (Vec::new(), InlineStatics::default(), cx.placed, Vec::new());
    }
    let breaks = choose_breaks(&make, &paragraphs, &mut atomics, block_style, width);
    let mut cx = make(atomics, false);
    cx.cap = breaks.cap;
    cx.force_break = breaks.force;
    for (i, p) in paragraphs.iter().enumerate() {
        cx.layout_paragraph(p, i, starts_after_break(&paragraphs, i));
    }
    cx.place_rest();
    let statics = take_statics(&mut cx);
    join_slices(&mut cx.lines);
    let initials = std::mem::take(&mut cx.initials);
    (cx.lines, statics, cx.placed, initials)
}

/// Takes the static positions and containing blocks recorded in `cx` (see [`InlineStatics`]).
fn take_statics<T: TextSystem>(cx: &mut InlineContext<'_, T>) -> InlineStatics {
    InlineStatics {
        cleared: cx.cleared,
        positions: std::mem::take(&mut cx.statics),
        atomics: std::mem::take(&mut cx.moved),
        containing: std::mem::take(&mut cx.cbs)
            .into_iter()
            .map(|c| (c.node, c.rect()))
            .collect(),
    }
}

/// Where an out-of-flow box in inline content would have been (its marker, see
/// [`OpenItem::abs`]), recorded when the line holding the marker is finished.
#[derive(Copy, Clone, Debug)]
pub(crate) struct StaticPos {
    /// Index of the box in the `abs` list of the block.
    pub abs: usize,
    /// The pen position at the marker (absolute px).
    pub x: f32,
    /// The top and height of the line, absolute px.
    pub y: f32,
    pub height: f32,
    /// Something precedes the marker on its line.
    pub content_before: bool,
    /// The innermost open `position: relative` inline element: the containing block of the box.
    pub containing: Option<lode_dom::NodeId>,
}

/// The first and last fragment (padding boxes, absolute px) of a `position: relative` inline
/// element: they bound its containing block for out-of-flow boxes.
struct CbTrack {
    node: lode_dom::NodeId,
    first: Rect,
    last: Rect,
    rtl: bool,
}

impl CbTrack {
    /// CSS 2.1 §10.1: from the first fragment's start edge and top to the last fragment's end
    /// edge and bottom (in the inline direction of the element).
    fn rect(&self) -> Rect {
        let (first, last) = (self.first, self.last);
        let (x0, x1) = if self.rtl {
            (last.x, first.x + first.width)
        } else {
            (first.x, last.x + last.width)
        };
        Rect {
            x: finite(x0),
            y: finite(first.y),
            width: non_negative(finite(x1 - x0)),
            height: non_negative(finite(last.y + last.height - first.y)),
        }
    }
}

/// How far an atomic inline laid out at the origin was moved to its place on a line, and the
/// `position: relative` inline element around it.
#[derive(Copy, Clone, Debug)]
pub(crate) struct MovedAtomic {
    item: usize,
    dx: f32,
    dy: f32,
    containing: Option<lode_dom::NodeId>,
}

/// An out-of-flow box in the atomic inline `item`, which is not its containing block.
pub(crate) struct Escaped<'b> {
    item: usize,
    pub abs: PendingAbs<'b>,
    /// The `position: relative` inline element around the atomic inline, if there is one.
    pub containing: Option<lode_dom::NodeId>,
}

/// What [`layout_inline`] knows about the out-of-flow boxes in the content.
#[derive(Default)]
pub(crate) struct InlineStatics {
    pub positions: Vec<StaticPos>,
    /// Where the atomic inlines were put.
    pub atomics: Vec<MovedAtomic>,
    /// The padding box (union over the line fragments, absolute px) of every `position:
    /// relative` inline element, by element, when the content has out-of-flow boxes.
    pub containing: Vec<(lode_dom::NodeId, Rect)>,
    /// How far below the last line the content ends, when a `<br>` that clears floats ends it.
    pub cleared: f32,
}

/// The first-line probe of [`layout_inline`]: lays the content out with the first-line styles on
/// everything to find where the first line ends. Returns the laid-out atomic inlines (reused for
/// the real layout) and the styling that applies the first-line styles up to that point, or
/// `None` when there is no content. Kept out of line so its context does not grow the frame of
/// [`layout_inline`], which is on the recursive path through atomic inlines.
#[inline(never)]
fn probe_first_line<'a, T: TextSystem + 'a>(
    make: &impl Fn(Vec<Option<Box<PlacedAtomic>>>, bool) -> InlineContext<'a, T>,
    items: &[InlineItem],
    engine: &BlockLayout<'_, T>,
    block_trim: lode_css::WhiteSpaceTrim,
    atomics: impl FnOnce() -> Vec<Option<Box<PlacedAtomic>>>,
) -> Option<(Vec<Option<Box<PlacedAtomic>>>, Styling)> {
    let probe = process_with_trim(items, engine.doc, Styling::probe(), block_trim);
    if probe.is_empty() {
        return None;
    }
    let mut cx = make(atomics(), true);
    let mut end = (items.len(), 0);
    for (i, p) in probe.iter().enumerate() {
        cx.layout_paragraph(p, i, starts_after_break(&probe, i));
        if let Some(cut) = cx.cut {
            end = p.source_after(cut).unwrap_or(end);
            break;
        }
    }
    Some((std::mem::take(&mut cx.atomics), Styling::until(end)))
}

/// The floats of the formatting context, where those of the lines are, and those that wait.
type FloatState = (Floats, Vec<Option<FloatRect>>, Vec<usize>);

#[derive(Default, Copy, Clone)]
struct BreakPlan {
    cap: Option<f32>,
    force: Option<(usize, usize)>,
}

/// Measure breaks without moving, cloning or translating any atomic subtree. Only
/// the final pass consumes boxes and commits the static positions and inline budget.
#[inline(never)]
fn choose_breaks<'a, T: TextSystem + 'a>(
    make: &impl Fn(Vec<Option<Box<PlacedAtomic>>>, bool) -> InlineContext<'a, T>,
    paragraphs: &[Paragraph],
    atomics: &mut Vec<Option<Box<PlacedAtomic>>>,
    style: &ComputedStyle,
    width: f32,
) -> BreakPlan {
    use lode_css::TextWrapStyle::{Balance, Pretty};
    let mut plan = BreakPlan::default();
    let limit = match style.text_wrap_style {
        Balance if style.wraps() => lode_css::MAX_BALANCE_LINES,
        Pretty if style.wraps() => lode_css::MAX_PRETTY_LINES,
        _ => return plan,
    };
    let balance = style.text_wrap_style == Balance;
    let mut measure = |plan: BreakPlan, limit: usize| {
        let mut trial = make(std::mem::take(atomics), false);
        trial.measuring = true;
        trial.cap = plan.cap;
        trial.force_break = plan.force;
        trial.abort_after = limit;
        for (i, p) in paragraphs.iter().enumerate() {
            trial.layout_paragraph(p, i, starts_after_break(paragraphs, i));
            if trial.lines.len() > limit || (balance && (trial.past_break || trial.overfull)) {
                break;
            }
        }
        *atomics = std::mem::take(&mut trial.atomics);
        let available = trial.lines.last().map_or(0., |l| l.rect.width);
        (
            if balance && trial.overfull {
                0
            } else {
                trial.lines.len()
            },
            trial.last_break,
            trial.last_content_width,
            available,
        )
    };
    let (target, last_break, last, _) = measure(plan, limit);
    if !(2..=limit).contains(&target) {
        return plan;
    }
    if balance {
        let (mut lo, mut hi) = (0., width);
        for _ in 0..BALANCE_STEPS {
            let mid = finite((lo + hi) / 2.);
            let trial = BreakPlan {
                cap: Some(mid),
                force: None,
            };
            if measure(trial, target).0 == target {
                hi = mid;
                plan = trial;
            } else {
                lo = mid;
            }
        }
    } else if let Some((para, cut)) = last_break
        && last < width / 4.
    {
        for step in 1..=PRETTY_STEPS {
            let Some(at) = cut.checked_sub(step) else {
                break;
            };
            let trial = BreakPlan {
                cap: None,
                force: Some((para, at)),
            };
            let (count, _, last, available) = measure(trial, target);
            if count == target && last >= width / 4. && last <= available + FIT_EPSILON {
                return trial;
            }
        }
    }
    plan
}

/// Whether paragraph `index` starts after a forced break: the previous paragraph ended at a
/// forced break and not at the end of a `::first-line` styled line.
fn starts_after_break(paragraphs: &[Paragraph], index: usize) -> bool {
    index
        .checked_sub(1)
        .and_then(|i| paragraphs.get(i))
        .is_some_and(|prev| prev.forced_end && !prev.soft_end)
}

/// The index of the item behind `item`, which is `items.len() + index` for the first-line style
/// of item `index`.
fn real_item(items: &[InlineItem], item: usize) -> usize {
    if item >= items.len() {
        item - items.len()
    } else {
        item
    }
}

/// The style of the text item `item` (a first-line item has the first-line style).
fn text_style(items: &[InlineItem], item: usize) -> Option<&ComputedStyle> {
    match items.get(real_item(items, item)) {
        Some(InlineItem::Text {
            style, first_line, ..
        }) => Some(if item >= items.len() {
            first_line.as_deref().unwrap_or(style)
        } else {
            style
        }),
        _ => None,
    }
}

/// The atomic inlines among `items` laid out by item index (empty when there are none). A plain
/// loop in its own frame: iterator adapter chains cost several frames per nesting level.
#[inline(never)]
fn layout_atomics<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    items: &'b [InlineItem],
    width: f32,
    cb_height: Option<f32>,
    escaped: &mut Vec<Escaped<'b>>,
) -> Vec<Option<Box<PlacedAtomic>>> {
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        if let InlineItem::Atomic(a) = item {
            if out.is_empty() {
                out.resize_with(items.len(), || None);
            }
            out[i] = Some(layout_atomic(engine, (i, a), width, cb_height, escaped));
        }
    }
    out
}

/// `text-indent` in px against the block container's content width `base`; negative values are
/// kept (unlike [`crate::block::resolve_lp`]).
pub(crate) fn resolve_indent(v: &LengthPercentage, base: f32) -> f32 {
    finite(match *v {
        LengthPercentage::Px(px) => px,
        LengthPercentage::Percent(p) => p / 100.0 * base,
        LengthPercentage::Calc(ref c) => c.resolve(base),
    })
}

/// Font and vertical extent (above / below the baseline, half-leading included)
/// of one style.
#[derive(Copy, Clone, Debug)]
pub(crate) struct ItemFont {
    pub(crate) font: FontId,
    pub(crate) size: f32,
    pub(crate) above: f32,
    pub(crate) below: f32,
    /// Font ascent and descent (the content area, no leading); for an atomic inline its
    /// margin box above and below the baseline.
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
    /// Used `line-height` in px (the basis of `vertical-align` percentages).
    pub(crate) line_height: f32,
    /// The x-height of the font in px (`ex`), for `vertical-align: middle`.
    pub(crate) x_height: f32,
}

/// How far the content area of inline text styled `style` reaches above and below its baseline.
pub fn content_area(text: &lode_text::FontContext, style: &ComputedStyle) -> (f32, f32) {
    let f = vertical_metrics(text, style);
    // As layout has them: in whole px.
    let m = TextSystem::metrics(text, f.font, f.size);
    (finite(m.ascent), finite(m.descent))
}

/// The used `line-height` of `style` in px (`normal`: the font's ascent + descent + line gap).
pub(crate) fn used_line_height<T: TextSystem>(text: &T, style: &ComputedStyle) -> f32 {
    vertical_metrics(text, style).line_height
}

pub(crate) fn vertical_metrics<T: TextSystem>(text: &T, style: &ComputedStyle) -> ItemFont {
    let font = select_font(text, style);
    let size = used_font_size(text, font, style);
    let m = text.metrics(font, size);
    let (ascent, descent) = (finite(m.ascent), finite(m.descent));
    let content = finite(ascent + descent);
    let line_height = match style.line_height {
        LineHeight::Normal if style.appearance == crate::box_gen::MENU_LINE => content,
        LineHeight::Normal => finite(content + finite(m.line_gap)),
        LineHeight::Px(v) => non_negative(v),
    };
    // The half above is in whole pixels and the half below takes the rest, as in other engines.
    let mut half_leading = finite((line_height - content) / 2.0);
    if text.whole_pixels() {
        half_leading = half_leading.floor();
    }
    let below = finite(line_height - content - half_leading);
    // `text-emphasis` marks need room above (below) the text; the leading may already have it.
    let (over, under) = crate::emphasis::mark_extent(text, style);
    ItemFont {
        font,
        size,
        above: if over > 0.0 {
            finite(ascent + half_leading).max(finite(ascent + over))
        } else {
            finite(ascent + half_leading)
        },
        below: if under > 0.0 {
            finite(descent + below).max(finite(descent + under))
        } else {
            finite(descent + below)
        },
        ascent,
        descent,
        line_height,
        // A ratio, not a measured outline: this runs for every inline item, and measuring
        // shapes and outlines a glyph each time (see `edge_metrics` for `text-box-edge`).
        x_height: finite(
            size * lode_css::font_unit_ratios(style.font_family, style.font_weight).ex,
        ),
    }
}

/// The measured x-height and cap height in px of the first available font of `style`, for
/// `text-box-edge: ex | cap` (the text system measures the `x` and `H` outlines, or reads the
/// font's `OS/2` cap height; a ratio of the em when it cannot). Called once per trimmed block,
/// not per inline item: measuring shapes and outlines a glyph.
pub(crate) fn edge_metrics<T: TextSystem>(text: &T, style: &ComputedStyle) -> (f32, f32) {
    let font = select_font(text, style);
    let size = used_font_size(text, font, style);
    let usable = |v: &f32| v.is_finite() && *v > 0.0 && *v <= 2.0 * size;
    let x_height = text.x_height(font, size).filter(usable).unwrap_or_else(|| {
        size * lode_css::font_unit_ratios(style.font_family, style.font_weight).ex
    });
    (finite(x_height), measured_cap_height(text, font, size))
}

/// The cap height of `font` at `size`, in px: the text system's measure when it is usable
/// (positive, finite and at most twice the size), else 0.7 em. Used for `text-box-edge: cap`
/// and for the cap-height sizing of `initial-letter` drop caps (CSS Inline Layout 3 §7.5.3).
pub(crate) fn measured_cap_height<T: TextSystem>(text: &T, font: FontId, size: f32) -> f32 {
    let usable = |v: &f32| v.is_finite() && *v > 0.0 && *v <= 2.0 * size;
    finite(
        text.cap_height(font, size)
            .filter(usable)
            .unwrap_or(0.7 * size),
    )
}

/// The ideographic em-box and ink edges of `style` in px above and below the baseline, for
/// `text-box-edge` and `line-fit-edge` (CSS Inline Layout 3 §3.2). Uses the text system's
/// metrics when it has them and they are within 0..=2 em, else the text ascent and descent
/// as §A.2 suggests.
pub(crate) fn ideographic_edges<T: TextSystem>(
    text: &T,
    style: &ComputedStyle,
    m: &ItemFont,
) -> ((f32, f32), (f32, f32)) {
    let font = select_font(text, style);
    let size = used_font_size(text, font, style);
    let over = non_negative(finite(m.ascent));
    let under = non_negative(finite(m.descent));
    let clean = |v: f32, fallback: f32| {
        if v.is_finite() && v >= 0.0 && v <= 2.0 * size {
            v
        } else {
            fallback
        }
    };
    match text.ideographic_metrics(font, size) {
        Some(im) => (
            (clean(im.over, over), clean(im.under, under)),
            (clean(im.ink_over, over), clean(im.ink_under, under)),
        ),
        None => ((over, under), (over, under)),
    }
}

/// Widths of the start and end edges (padding + border + margin on that side) of an inline element
/// whose containing block is `cbw` wide. Auto margins are 0; a negative margin may make an edge
/// negative.
pub(crate) fn edge_widths(style: &ComputedStyle, cbw: f32, flipped: bool) -> (f32, f32) {
    let margin = |m| resolve_margin(m, cbw).unwrap_or(0.0);
    let start = resolve_lp(&style.padding.left, cbw)
        + non_negative(style.border_width.left)
        + margin(&style.margin.left);
    let end = resolve_lp(&style.padding.right, cbw)
        + non_negative(style.border_width.right)
        + margin(&style.margin.right);
    if flipped {
        (finite(end), finite(start))
    } else {
        (finite(start), finite(end))
    }
}

/// An atomic inline laid out with its margin box's top left corner at (0, 0),
/// waiting to be placed on a line.
#[derive(Debug)]
pub(crate) struct PlacedAtomic {
    pub(crate) layout: LayoutBox,
    /// Margin box width (its advance on the line).
    pub(crate) advance: f32,
    /// Margin box extent above and below its baseline.
    pub(crate) above: f32,
    pub(crate) below: f32,
}

/// Sizes and lays out an `inline-block` in a line of width `cbw`. Out of line
/// to keep the recursive frames small.
#[inline(never)]
fn layout_atomic<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    (item, a): (usize, &'b AtomicItem),
    cbw: f32,
    cb_height: Option<f32>,
    escaped: &mut Vec<Escaped<'b>>,
) -> Box<PlacedAtomic> {
    // A horizontal `inline-block` on a line of a vertical block container (marked by the
    // transposed copy, see `vertical`): laid out in its own horizontal axes.
    if matches!(
        a.node.extra.as_deref(),
        Some(crate::box_gen::BoxExtra::Orthogonal)
    ) && let Some(placed) = engine.layout_orthogonal_atomic(a, cbw, cb_height)
    {
        return placed;
    }
    let width = atomic_width(engine, a, cbw, cb_height);
    let cb = ContainingBlock {
        x: 0.0,
        width: cbw,
        height: cb_height,
        rtl: false,
        justify_items: lode_css::AlignItems::Stretch,
        trim_start: false,
        trim_end: false,
    };
    let mut r = engine.layout_block(
        &a.node,
        cb,
        0.0,
        CollapsedMargin::default(),
        Flow::Atomic {
            width,
            // A transposed copy of a vertical box does not outlive its layout.
            claims: engine.vertical_mode.get().is_some() || engine.vertical_depth.get() > 0,
        },
    );
    keep_escaped(item, &mut r, escaped);
    let baseline = engine.control_baseline(&a.node, &r);
    let mut placed = place_atomic(&a.node.style, r, baseline);
    if let Some(crate::box_gen::BoxExtra::Ruby { annotation, align }) = a.node.extra.as_deref() {
        adjust_ruby_align(&mut placed.layout, *annotation, *align);
    }
    placed
}

/// Aligns the annotation, or the base under a wider one, by `ruby-align` (CSS Ruby 1 §4.3). Boxes
/// containing atomic children and vertical columns keep their natural layout.
#[inline(never)]
fn adjust_ruby_align(layout: &mut LayoutBox, annotation: usize, align: RubyAlign) {
    if align == RubyAlign::Start || annotation >= layout.children.len() {
        return;
    }
    let width = layout.dimensions.content.width;
    // Only the pair of one base and one annotation: with more, each has a place of its own.
    let pair = layout.children.len() == 2;
    for (i, child) in layout.children.iter_mut().enumerate() {
        if i == annotation || pair {
            for line in child.lines.iter_mut() {
                align_ruby_line(line, width, align);
            }
        }
    }
}

/// Shares the free space of `line` out over its justification opportunities: after a space and on
/// both sides of an ideograph, across the runs that markup and font fallback split it into.
/// Without one it is centred.
fn align_ruby_line(line: &mut LineBox, width: f32, align: RubyAlign) {
    if line.vertical || !line.atomics.is_empty() || line.fragments.is_empty() {
        return;
    }
    let mut left = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    let mut chars = Vec::new();
    for f in &line.fragments {
        left = left.min(f.origin.x);
        right = right.max(f.origin.x + f.width);
        chars.extend(f.glyphs.chunk_by(|a, b| a.cluster == b.cluster).map(|c| {
            let at = c.first().map_or(0, |g| g.cluster as usize);
            f.text.get(at..).and_then(|t| t.chars().next())
        }));
    }
    let extra = width - (right - left);
    if !extra.is_finite() || extra <= 1e-3 {
        return;
    }
    let ideograph = |c: Option<char>| c.is_some_and(is_autospace_ideograph);
    let opportunity = |i: usize| {
        i + 1 < chars.len()
            && (matches!(chars[i], Some(' ' | '\u{a0}'))
                || ideograph(chars[i])
                || ideograph(chars[i + 1]))
    };
    let count = (0..chars.len()).filter(|&i| opportunity(i)).count() as f32;
    let (first, gap) = match align {
        RubyAlign::SpaceBetween if count > 0. => (0., extra / count),
        RubyAlign::SpaceAround if count > 0. => (extra / (2. * (count + 1.)), extra / (count + 1.)),
        _ => (extra / 2., 0.),
    };
    let mut seen = 0;
    let mut moved = first;
    for f in &mut line.fragments {
        f.origin.x = finite(f.origin.x - left + moved);
        if gap == 0. {
            continue;
        }
        let mut glyphs = f.glyphs.to_vec();
        for cluster in glyphs.chunk_by_mut(|a, b| a.cluster == b.cluster) {
            if opportunity(seen)
                && let Some(last) = cluster.last_mut()
            {
                last.x_advance = finite(last.x_advance + gap);
                f.width = finite(f.width + gap);
                moved += gap;
            }
            seen += 1;
        }
        f.glyphs = glyphs.into();
    }
}

/// The used content width of an atomic inline in a line of width `cbw`. Out of line so that
/// its locals stay off the recursive frame of [`layout_atomic`].
#[inline(never)]
pub(crate) fn atomic_width<T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    a: &AtomicItem,
    cbw: f32,
    cb_height: Option<f32>,
) -> f32 {
    let style = &a.node.style;
    // A replaced element (`<img>`): CSS 2.2 §10.3.2, see [`crate::replaced`].
    if let Some(r) = a.node.replaced() {
        return crate::replaced::used_size(style, r.natural(style), Some(cbw), cb_height).0;
    }
    let edges = horizontal_edges(style, cbw);
    let margins = resolve_margin(&style.margin.left, cbw).unwrap_or(0.0)
        + resolve_margin(&style.margin.right, cbw).unwrap_or(0.0);
    let available = non_negative(cbw - margins - edges);
    // An intrinsic size keyword (CSS Box Sizing 3 §2.1) overrides the shrink-to-fit width.
    let sizes = width_sizes(
        style,
        Some(cbw),
        edges,
        Some(available),
        style.size_keywords.any().then(|| engine.atomic_content(a)),
        margins,
    );
    let limits = (sizes.min.unwrap_or(0.0), sizes.max.unwrap_or(MAX_COORD));
    // With `aspect-ratio` and a definite height an auto width follows from the height (CSS Box
    // Sizing 4 §7).
    let definite = sizes
        .width
        .or_else(|| crate::aspect::atomic_width_from_height(style, cbw, cb_height));
    let width = match definite {
        Some(w) => w,
        // Shrink-to-fit (CSS 2.1 §10.3.5); auto margins are 0.
        None => {
            let c = engine.atomic_content(a);
            c.min.max(available).min(c.max)
        }
    };
    // An `inline-table` is never narrower than its min-content width (CSS 2.1 §17.5.2.2).
    let width = if style.display.is_table() {
        width.max(engine.atomic_content(a).min)
    } else {
        width
    };
    clamp_size(width, limits)
}

/// The placed atomic inline for the laid-out box `r`. A form control can have a baseline of its
/// own, `control`.
#[inline(never)]
pub(crate) fn place_atomic(
    style: &ComputedStyle,
    r: Box<BlockResult<'_>>,
    control: Option<f32>,
) -> Box<PlacedAtomic> {
    let r = *r;
    let m = r.layout.dimensions.margin_box();
    let height = finite(m.height);
    // An inline-block that is a scroll container uses its bottom margin edge (CSS 2.2 §10.8.1);
    // overflow: clip suppresses painting outside the box without making it one. The baseline of a
    // flex, grid or table container that scrolls is that of its content where it starts, not
    // outside its border box (CSS Align 3 §9.1).
    // `baseline-source` (CSS Inline Layout 3 §4.2.1) picks the first or last baseline of the
    // box's contents; `auto` keeps what the box's own baseline is (the last line of an
    // inline-block, the first baseline of an inline flex, grid or table box). A box without
    // the requested baseline uses its bottom margin edge, like an inline-block without lines.
    let baseline = match style.baseline_source {
        lode_css::BaselineSource::Auto => r.baseline,
        lode_css::BaselineSource::First => r.first_baseline,
        lode_css::BaselineSource::Last => r.last_baseline,
    };
    let scrolls = style.overflow_x.is_scrollable() || style.overflow_y.is_scrollable();
    let above = match control.or(baseline) {
        Some(b) if control.is_some() || !scrolls => finite(b - m.y),
        Some(b)
            if matches!(
                style.display,
                lode_css::Display::InlineFlex
                    | lode_css::Display::InlineGrid
                    | lode_css::Display::InlineTable
            ) =>
        {
            let border = r.layout.dimensions.border_box();
            let end = border.y + non_negative(border.height);
            finite(b.min(end).max(border.y) - m.y)
        }
        _ => height,
    };
    Box::new(PlacedAtomic {
        advance: non_negative(m.width),
        above,
        below: finite(height - above),
        layout: r.layout,
    })
}

/// What a [`Piece`] is besides text.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Edge {
    /// Text or an atomic inline.
    None,
    /// The start edge of an inline element (item: its `Open`).
    Open,
    /// The end edge of an inline element (item: its `Close`).
    Close,
}

/// The text of the piece of an atomic inline: [`OBJECT_REPLACEMENT`].
const OBJECT_REPLACEMENT_STR: &str = "\u{FFFC}";
const _: () = assert!(OBJECT_REPLACEMENT as u32 == 0xFFFC);

/// The text of a [`Piece`]: a range of its paragraph's text (pieces never outlive the paragraph
/// they were shaped from, except start edges, which have no text), or a fixed string.
#[derive(Clone, Debug)]
enum PieceText {
    Para(Range<usize>),
    Fixed(&'static str),
}

impl PieceText {
    /// The text, with `para` the text of the paragraph the piece belongs to.
    fn get<'s>(&self, para: &'s str) -> &'s str {
        match self {
            PieceText::Para(r) => para.get(r.clone()).unwrap_or(""),
            PieceText::Fixed(s) => s,
        }
    }
}

/// The glyphs of a [`Piece`]: one, held inline (a space or a tab, the most common pieces after
/// words), any number, or the shared slice of a [`LayoutCache`] entry (copied only if changed).
#[derive(Clone, Debug)]
enum PieceGlyphs {
    One(ShapedGlyph),
    Many(Vec<ShapedGlyph>),
    Shared(std::sync::Arc<[ShapedGlyph]>),
}

impl Default for PieceGlyphs {
    fn default() -> Self {
        PieceGlyphs::Many(Vec::new())
    }
}

impl From<Vec<ShapedGlyph>> for PieceGlyphs {
    fn from(glyphs: Vec<ShapedGlyph>) -> Self {
        PieceGlyphs::Many(glyphs)
    }
}

impl std::ops::Deref for PieceGlyphs {
    type Target = [ShapedGlyph];
    fn deref(&self) -> &[ShapedGlyph] {
        match self {
            PieceGlyphs::One(g) => std::slice::from_ref(g),
            PieceGlyphs::Many(v) => v,
            PieceGlyphs::Shared(v) => v,
        }
    }
}

impl std::ops::DerefMut for PieceGlyphs {
    fn deref_mut(&mut self) -> &mut [ShapedGlyph] {
        match self {
            PieceGlyphs::One(g) => std::slice::from_mut(g),
            PieceGlyphs::Many(v) => v,
            PieceGlyphs::Shared(v) => std::sync::Arc::make_mut(v),
        }
    }
}

impl PieceGlyphs {
    /// A copy of these glyphs, inline when there is one.
    fn copy(&self) -> Self {
        match &**self {
            [one] => PieceGlyphs::One(*one),
            _ => self.clone(),
        }
    }

    fn into_shared(self) -> std::sync::Arc<[ShapedGlyph]> {
        match self {
            PieceGlyphs::One(g) => std::sync::Arc::from([g]),
            PieceGlyphs::Many(v) => v.into(),
            PieceGlyphs::Shared(v) => v,
        }
    }
}

/// A shaped slice of a paragraph belonging to one inline item.
#[derive(Debug)]
struct Piece {
    edge: Edge,
    item: usize,
    text: PieceText,
    glyphs: PieceGlyphs,
    width: f32,
    /// Synthesized small capitals: shaped and drawn at `SMALL_CAPS_SCALE` of the item's size.
    small: bool,
    /// A space at the end of a segment that does not count towards fitting at the end of a line.
    hang: bool,
    /// With `hang`: preserved (`pre-wrap`), so it stays on the line, only excluded from
    /// alignment; otherwise a collapsible space, removed at the end of a line. For an edge: the
    /// element has a `vertical-align`, which keeps the text on both sides of the edge apart.
    keep: bool,
    /// A preserved space hanging at the end of the line (set when the line is finished): it is
    /// not part of alignment and gets no justification.
    hung: bool,
    /// The bidi embedding level (UAX #9; 0 without bidi text). Odd levels are shaped right to
    /// left and are not merged with their neighbours (see [`InlineContext::finish_line`]).
    level: u8,
    /// `text-combine-upright: all` in a vertical writing mode: the scale of the horizontally
    /// combined run drawn in this piece's one-em cell, `None` otherwise.
    combine: Option<Combine>,
}

/// Whether `c` is a CJK ideograph or kana for `text-autospace` (a conservative subset of the
/// CSS Text 4 ideographic classes: Han, kana, Hangul and their extensions).
fn is_autospace_ideograph(c: char) -> bool {
    matches!(c,
        '\u{3040}'..='\u{30FF}'
            | '\u{31F0}'..='\u{31FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7A3}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{2FFFD}'
            | '\u{30000}'..='\u{3FFFD}')
}

/// A piece of a `text-combine-upright: all` composition: the scale of the horizontal run in its
/// one-em cell, the natural advance of the pieces of the cell before this one and the natural
/// advance of the whole cell (the pieces of one cell may be in several inline elements).
#[derive(Clone, Copy, Debug)]
struct Combine {
    scale: f32,
    before: f32,
    total: f32,
}

/// Whether this vertical text run forms one horizontal cell.
fn combine_cell(mode: TextCombineUpright, text: &str) -> bool {
    let max = match mode {
        TextCombineUpright::All => return true,
        TextCombineUpright::None => return false,
        TextCombineUpright::Digits => 2,
        TextCombineUpright::Digits3 => 3,
        TextCombineUpright::Digits4 => 4,
    };
    (2..=max).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit())
}

fn is_autospace_alpha_numeric(c: char, mode: TextAutospace) -> bool {
    !is_autospace_ideograph(c)
        && match mode {
            TextAutospace::Alpha => c.is_alphabetic(),
            TextAutospace::Numeric => c.is_numeric(),
            TextAutospace::NoAutospace => false,
            _ => c.is_alphanumeric(),
        }
}

/// Adds the 1/8 em `text-autospace: normal` spacing between adjacent ideographs and
/// non-ideographic letters or digits in `text`, widening the glyph before each such boundary.
/// Returns the total width added, px.
#[inline(never)]
fn add_autospace(text: &str, glyphs: &mut [ShapedGlyph], size: f32, mode: TextAutospace) -> f32 {
    let extra = 0.125 * non_negative(size);
    if !(extra.is_finite() && extra > 0.0) {
        return 0.0;
    }
    let mut added = 0.0f32;
    let mut prev: Option<char> = None;
    for (boundary, c) in text.char_indices() {
        if let Some(p) = prev {
            let boundary_gap = (is_autospace_ideograph(p) && is_autospace_alpha_numeric(c, mode))
                || (is_autospace_alpha_numeric(p, mode) && is_autospace_ideograph(c));
            if boundary_gap
                && let Some(g) = glyphs
                    .iter_mut()
                    .rev()
                    .find(|g| (g.cluster as usize) < boundary)
            {
                g.x_advance += extra;
                added += extra;
            }
        }
        prev = Some(c);
    }
    added
}

/// Whether `c` is a fullwidth CJK punctuation character for `text-spacing-trim`. Includes the
/// quotation marks and middle dots CSS Text 4 §8.6 lists alongside the CJK blocks.
/// The set is explicit (opening, closing and middle dot), so fullwidth letters, digits and the
/// letter-like marks in the same blocks (々 〆 〇) are not punctuation.
fn is_fullwidth_punctuation(c: char) -> bool {
    is_fullwidth_opening(c) || is_fullwidth_middle_dot(c) || is_fullwidth_closing(c)
}

/// Whether `c` is a fullwidth opening punctuation (blank half on its left side).
fn is_fullwidth_opening(c: char) -> bool {
    matches!(
        c,
        '（' | '「'
            | '『'
            | '【'
            | '〈'
            | '《'
            | '〔'
            | '［'
            | '｛'
            | '〖'
            | '〘'
            | '〚'
            | '\u{2018}'
            | '\u{201C}'
            | '\u{301D}'
            | '\u{FF5F}'
            | '\u{FF62}'
    )
}

/// Whether `c` is a fullwidth middle dot punctuation character for `text-spacing-trim`.
fn is_fullwidth_middle_dot(c: char) -> bool {
    matches!(c, '\u{00B7}' | '\u{2027}' | '\u{30FB}')
}

/// Whether `c` is a fullwidth closing punctuation character for `text-spacing-trim`.
fn is_fullwidth_closing(c: char) -> bool {
    matches!(
        c,
        '、' | '。'
            | '，'
            | '．'
            | '：'
            | '；'
            | '！'
            | '？'
            | '）'
            | '」'
            | '』'
            | '】'
            | '〉'
            | '》'
            | '〕'
            | '］'
            | '｝'
            | '〗'
            | '〙'
            | '〛'
            | '\u{2019}'
            | '\u{201D}'
            | '\u{301E}'
            | '\u{301F}'
            | '\u{FF60}'
            | '\u{FF63}'
    )
}

/// Which blank side of a fullwidth punctuation glyph is trimmed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum TrimSide {
    /// The left (horizontal) or top (vertical) half: opening punctuation.
    Left,
    /// The right (horizontal) or bottom (vertical) half: closing punctuation.
    Right,
    /// Both sides equally: a centered middle dot.
    Center,
}

/// Trims half the advance of `g` on `side` and returns the width removed. The offset keeps the
/// ink on its side: an opening punctuation moves left, a closing one stays, and a centered
/// middle dot moves left by half the trim.
fn trim_punctuation_glyph(g: &mut ShapedGlyph, side: TrimSide) -> f32 {
    let trim = 0.5 * g.x_advance.max(0.0);
    g.x_advance -= trim;
    match side {
        TrimSide::Left => g.x_offset -= trim,
        TrimSide::Right => {}
        TrimSide::Center => g.x_offset -= 0.5 * trim,
    }
    trim
}

/// Whether `trim` collapses adjacent fullwidth punctuation pairs. `TrimAll` trims every
/// punctuation character on its own instead.
fn trims_adjacent(trim: TextSpacingTrim) -> bool {
    matches!(
        trim,
        TextSpacingTrim::Normal
            | TextSpacingTrim::SpaceFirst
            | TextSpacingTrim::TrimStart
            | TextSpacingTrim::TrimBoth
            | TextSpacingTrim::Punctuation
    )
}

/// Whether `trim` trims a fullwidth closing punctuation at the end of a line (CSS Text 4 §8.6):
/// always for `trim-both`, and only when the line would otherwise not fit (`allow-end`) for
/// `normal`, `space-first` and `trim-start`.
fn trims_line_end(trim: TextSpacingTrim) -> bool {
    matches!(
        trim,
        TextSpacingTrim::Normal
            | TextSpacingTrim::SpaceFirst
            | TextSpacingTrim::TrimStart
            | TextSpacingTrim::TrimBoth
    )
}

/// Whether `trim` has the `allow-end` line-end rule: it trims a fullwidth closing punctuation
/// only when the line would otherwise not fit (CSS Text 4 §8.6). `punctuation` keeps line ends
/// full-width.
fn trims_allow_end(trim: TextSpacingTrim) -> bool {
    trims_line_end(trim) && trim != TextSpacingTrim::TrimBoth
}

/// Trims the blank half between adjacent fullwidth punctuation characters in `text` (CSS Text 4
/// `text-spacing-trim`): an opening punctuation after any punctuation, else the punctuation
/// before an opening, loses half its advance, where the face `trims`. Returns the total width
/// removed, px.
#[inline(never)]
fn trim_punctuation_pairs(
    text: &str,
    glyphs: &mut [ShapedGlyph],
    trims: impl Fn(FontId) -> bool,
) -> f32 {
    let mut removed = 0.0f32;
    let mut prev: Option<(char, usize)> = None;
    for (start, c) in text.char_indices() {
        if let Some((p, p_start)) = prev
            && is_fullwidth_punctuation(p)
            && is_fullwidth_punctuation(c)
        {
            if is_fullwidth_opening(c) {
                if let Some(g) = glyphs.iter_mut().find(|g| g.cluster as usize == start)
                    && trims(g.font)
                {
                    removed += trim_punctuation_glyph(g, TrimSide::Left);
                }
            } else if let Some(g) = glyphs
                .iter_mut()
                .rev()
                .find(|g| (g.cluster as usize) >= p_start && (g.cluster as usize) < start)
                .filter(|g| trims(g.font))
            {
                removed += trim_punctuation_glyph(g, TrimSide::Right);
            }
        }
        prev = Some((c, start));
    }
    removed
}

/// Trims every fullwidth opening, closing and middle dot punctuation character in `text`
/// (`text-spacing-trim: trim-all`, CSS Text 4 §8.6): each loses half its advance regardless of
/// its neighbours or its position on the line. Returns the total width removed, px.
#[inline(never)]
fn trim_all_punctuation(
    text: &str,
    glyphs: &mut [ShapedGlyph],
    trims: impl Fn(FontId) -> bool,
) -> f32 {
    let mut removed = 0.0f32;
    let mut last_cluster = None;
    for g in glyphs.iter_mut() {
        if last_cluster == Some(g.cluster) {
            continue;
        }
        last_cluster = Some(g.cluster);
        let Some(c) = text
            .get(g.cluster as usize..)
            .and_then(|s| s.chars().next())
        else {
            continue;
        };
        let side = if is_fullwidth_opening(c) {
            TrimSide::Left
        } else if is_fullwidth_middle_dot(c) {
            TrimSide::Center
        } else if is_fullwidth_closing(c) {
            TrimSide::Right
        } else {
            continue;
        };
        if trims(g.font) {
            removed += trim_punctuation_glyph(g, side);
        }
    }
    removed
}

/// OpenType features with optional Unicode ranges, in the order they apply.
pub(crate) type FeatureList = Vec<FontFeatureSetting>;

struct InlineContext<'a, T> {
    items: &'a [InlineItem],
    text: &'a T,
    ink: InkCache<'a, T>,
    /// Shaped text kept across layouts, if the caller passed one (see [`crate::LayoutCache`]).
    cache: Option<&'a LayoutCache>,
    /// Laid-out atomic inlines by item index (empty when there are none);
    /// taken when placed on a line.
    atomics: Vec<Option<Box<PlacedAtomic>>>,
    fonts: Vec<Option<ItemFont>>,
    /// The OpenType features of each item's style, by item index (see [`Self::item_features`]).
    features: Vec<Option<FeatureList>>,
    /// An emptied piece buffer for [`Self::shape_segment`] to reuse.
    spare: Vec<Piece>,
    /// An emptied line buffer for [`Self::finish_line`] to hand back as the next line.
    line_spare: Vec<Piece>,
    /// Emptied buffers of [`Self::finish_line`] for the next line: its merged runs, the joined
    /// glyphs of a run of several pieces (copied into the run's shared slice), and the frames,
    /// open-element and run placements of [`Self::align_line`].
    run_spare: Vec<LineRun>,
    joined_spare: Vec<ShapedGlyph>,
    align_spare: AlignBuffers,
    /// Whether the text of the paragraph being laid out holds a tab (see
    /// [`Self::layout_paragraph`]).
    para_tabs: bool,
    /// The shaping of a lone space by `item * 2 + rtl` (see [`Self::shape_segment`]), filled on
    /// first use (empty until then).
    space_runs: Vec<Option<(PieceGlyphs, f32)>>,
    /// `Open` items whose `Close` has not been shaped yet (to size the end edge).
    shaping_open: Vec<usize>,
    /// `Open` items of the elements open at the end of the lines finished so far.
    open: Vec<usize>,
    /// Start edges of the line finished last that belong on the next one (see
    /// [`Self::finish_line`]), for the next paragraph when the line ended its paragraph.
    carry: Vec<Piece>,
    strut: ItemFont,
    /// The document has the line height quirk (`Document::line_height_quirk`).
    line_height_quirk: bool,
    /// The first-line style of the block (see the module docs) and the strut it gives the
    /// first line.
    first_line: Option<&'a FirstLine>,
    first_strut: Option<ItemFont>,
    /// Only the first line is wanted, as far as where it ends (`cut`: the paragraph offset
    /// where it ended): nothing is placed.
    probe: bool,
    measuring: bool,
    last_content_width: f32,
    cut: Option<usize>,
    /// The block's style when `text-overflow: ellipsis` is in effect (see [`apply_ellipsis`]).
    ellipsis: Option<&'a ComputedStyle>,
    align: TextAlign,
    align_last: TextAlignLast,
    /// `text-justify`: how `justify` distributes the free space of a line.
    justify: TextJustify,
    /// The block's own style (its `direction` and `unicode-bidi` start the bidi analysis).
    block: &'a ComputedStyle,
    /// The block's `direction` is `rtl`: `text-align: start | end` and `text-indent` follow it.
    rtl: bool,
    /// The bidi levels of the paragraph being laid out (`None`: plain left-to-right text).
    bidi: Option<ParaBidi>,
    /// The bidi level of the edges of each `Open` item (by item index), set when its start edge
    /// is made so that the end edge gets the same one.
    open_levels: Vec<u8>,
    x: f32,
    y: f32,
    /// The containing block's block-start content edge, in the same coordinates as `y`
    /// (the top of the first line before floats or a drop cap move it).
    block_top: f32,
    width: f32,
    /// The definite content height of the block, for percentage `top`/`bottom` of a
    /// `position: relative` element (`None`: indefinite, so a percentage counts as `auto`).
    cb_height: Option<f32>,
    /// `text-indent`: the indent in px, may be negative. Which lines it applies to depends on
    /// [`Self::indent_hanging`] and [`Self::indent_each_line`].
    indent: f32,
    /// `text-indent: hanging`: inverts which lines are indented.
    indent_hanging: bool,
    /// `text-indent: each-line`: the first line after a forced break is indented too.
    indent_each_line: bool,
    /// The paragraph being laid out starts after a forced break.
    para_after_break: bool,
    /// The line [`Self::finish_line`] is called for ends at a forced break.
    forced_end: bool,
    /// The line being finished ends at a forced break.
    line_break: bool,
    /// The line being built is the first line of its paragraph.
    line_first_of_para: bool,
    lines: Vec<LineBox>,
    /// Inline box fragments the layout pass may still create ([`MAX_INLINE_BOX_FRAGMENTS`]).
    box_budget: &'a std::cell::Cell<usize>,
    /// The floats of the block formatting context (absolute coordinates).
    floats: Floats,
    /// The drop cap exclusion areas created by this content (CSS Inline Layout 3 §7.9).
    initials: Vec<InitialExclusion>,
    /// The side and bottom of the active drop cap exclusion: an inline-start float on a later
    /// line clears it (§7.9.3).
    initial_cap: Option<(lode_css::Float, f32)>,
    /// The floats of the content, and where each of them is once a line has met it.
    line_floats: &'a [LineFloat],
    /// The line each float of the content was first met on.
    float_line: Vec<Option<usize>>,
    placed: Vec<Option<FloatRect>>,
    /// Floats that do not fit on the line being built: they go below it.
    waiting: Vec<usize>,
    /// The horizontal range `(left, right)` of the line being built: the content box minus the
    /// margin boxes of the floats beside the line (see [`Self::refresh_range`]).
    range: (f32, f32),
    /// The height of the tallest atomic inline on the line being built, once it exceeds the
    /// strut: the floats beside the line are those that intersect this extent (0 when none).
    line_ext: f32,
    /// `text-wrap: balance` trial: lines break as if the line were this wide (px) but are aligned
    /// within the full range.
    cap: Option<f32>,
    /// How far the forced break after the last line moved what follows, to clear floats.
    cleared: f32,
    /// Whether a forced break came before the line being built.
    past_break: bool,
    /// Whether a line is wider than the space for it or a word was broken because it is too long: a
    /// width where that happens balances nothing.
    overfull: bool,
    /// Stop laying out once there are more than this many lines (a balance or `pretty` trial that
    /// already has more lines than the unbalanced layout).
    abort_after: usize,
    /// `text-wrap: pretty` trial: break the line at cut `1` of paragraph `0` (a soft break, see
    /// [`Self::layout_paragraph`]) as if the text after it did not fit.
    force_break: Option<(usize, usize)>,
    /// The paragraph and cut where the last soft break started the line after it (`None` before
    /// the first line and after a forced break inside a paragraph, where no word moves across
    /// one): where `text-wrap: pretty` moves the break of the line before the last one.
    last_break: Option<(usize, usize)>,
    /// Out-of-flow markers placed so far (see [`StaticPos`]).
    statics: Vec<StaticPos>,
    /// The atomic inlines placed so far.
    moved: Vec<MovedAtomic>,
    /// Padding boxes of the first and last fragments of the `position: relative` inline
    /// elements (only kept when the content has out-of-flow boxes, `track`).
    cbs: Vec<CbTrack>,
    /// Index into `cbs` by element.
    cb_index: lode_dom::NodeMap<usize>,
    track: bool,
    /// `position: relative` elements whose start edge opens the line after the one being
    /// finished (see [`Self::layout_paragraph`]).
    next_edges: Vec<lode_dom::NodeId>,
    /// The writing mode of the transposed vertical block being laid out (`None` outside one):
    /// each text fragment is classified upright or sideways for painting.
    vertical: Option<lode_css::WritingMode>,
}

impl<T: TextSystem> InlineContext<'_, T> {
    /// Computes the range of the line being built, at `self.y` (CSS 2.1 §9.5: the line is
    /// shortened by the left and right floats whose margin boxes intersect its vertical
    /// extent). The extent is the line's top edge plus the height of the line's strut, the
    /// height the line has before its content is known; a line that turns out taller (a
    /// bigger font, an atomic inline) keeps the range of that estimate, so a float that
    /// starts below the estimate does not shorten it. Call after changing `self.y`.
    fn refresh_range(&mut self) {
        let right = finite(self.x + self.width);
        self.range = if self.floats.is_empty() {
            (self.x, right)
        } else {
            self.floats.range(self.y, self.line_extent(), self.x, right)
        };
    }

    /// The width available to a line whose top edge is at `y`, with the strut's height as its
    /// extent (see [`Self::refresh_range`]).
    fn width_at(&self, y: f32) -> f32 {
        let strut = self.cur_strut();
        let right = finite(self.x + self.width);
        let (l, r) = self
            .floats
            .range(y, finite(strut.above + strut.below), self.x, right);
        non_negative(r - l)
    }

    /// The vertical extent the floats are matched against for the line being built: the height
    /// of its strut, or of the tallest atomic inline on it so far when that is taller.
    fn line_extent(&self) -> f32 {
        let strut = self.cur_strut();
        finite((strut.above + strut.below).max(self.line_ext))
    }

    /// The margin box height of the tallest atomic inline among `pieces` (0 without one).
    fn atomic_extent(&self, pieces: &[Piece]) -> f32 {
        pieces
            .iter()
            .filter_map(|p| self.atomics.get(p.item).and_then(|a| a.as_deref()))
            .map(|a| finite(a.above + a.below))
            .fold(0.0, f32::max)
    }

    /// The width of the line being built if its extent were `ext` (see [`Self::line_extent`]).
    fn width_for_extent(&self, ext: f32) -> f32 {
        let right = finite(self.x + self.width);
        let (l, r) = self.floats.range(self.y, ext, self.x, right);
        let full = non_negative(r - l - self.line_indent());
        self.cap.map_or(full, |c| full.min(c))
    }

    /// Moves the line being built, which holds no content yet, down to the next float bottom
    /// until `need` (the width of its first unbreakable piece, with the indent not counted)
    /// fits beside the floats, or no float is beside it any more (CSS 2.1 §9.5: "If a shortened
    /// line box is too small to contain any content, then the line box is shifted downward
    /// until either some content fits or there are no more floats present"). Each step passes
    /// at least one float bottom, so it runs at most once per float.
    fn move_below_floats(&mut self, need: f32) {
        for _ in 0..=self.floats.len() {
            if need <= self.line_width() + FIT_EPSILON {
                return;
            }
            let Some(bottom) = self.floats.next_bottom(self.y, self.line_extent()) else {
                return;
            };
            self.y = finite(bottom);
            self.refresh_range();
        }
    }

    /// The float that `piece` is the marker of, if it is still to be placed.
    fn float_marker(&self, piece: &Piece) -> Option<usize> {
        if piece.edge != Edge::Open {
            return None;
        }
        let abs = self.open_item(piece.item)?.abs?;
        let i = self
            .line_floats
            .binary_search_by_key(&abs, |f| f.abs)
            .ok()?;
        (self.placed[i].is_none() && !self.waiting.contains(&i)).then_some(i)
    }

    /// Places the float `i`, met on the line being built (CSS 2.1 §9.5.1): beside the line when
    /// it fits there with the content of width `used` before it, else below the line. The floats
    /// after one that waits do too (rule 5). The line has no content yet when `used` is `None`.
    #[inline(never)]
    fn meet_float(&mut self, i: usize, used: Option<f32>) {
        if let Some(slot) = self.float_line.get_mut(i)
            && slot.is_none()
        {
            *slot = Some(self.lines.len());
        }
        let f = &self.line_floats[i];
        let fits = used.is_none_or(|w| {
            w + f.width <= self.full_line_width() + FIT_EPSILON
                && !self.floats.pushes_down(f, self.y)
        });
        if self.waiting.is_empty() && fits {
            self.place_float(i);
        } else {
            self.waiting.push(i);
        }
    }

    fn place_float(&mut self, i: usize) {
        let f = &self.line_floats[i];
        let mut y = self.y;
        // An inline-start float originating on a later line adjacent to a (sunk) initial letter
        // clears the cap (CSS Inline Layout 3 §7.9.3). One on the first line moves past the
        // initial letter instead, which the cap then clears.
        if let Some((side, bottom)) = self.initial_cap
            && self
                .float_line
                .get(i)
                .copied()
                .flatten()
                .is_some_and(|l| l > 0)
            && f.side == side
        {
            y = finite(y.max(bottom));
        }
        self.placed[i] = Some(self.floats.place_in_line(f, y, (self.x, self.width)));
        self.refresh_range();
    }

    /// Places the floats that waited for the line before `self.y` to end.
    fn place_waiting(&mut self) {
        for i in std::mem::take(&mut self.waiting) {
            self.place_float(i);
        }
    }

    /// Places the floats that no line met.
    #[inline(never)]
    fn place_rest(&mut self) {
        self.place_waiting();
        for i in 0..self.placed.len() {
            if self.placed[i].is_none() {
                self.place_float(i);
            }
        }
    }

    /// Meets the floats in `segment`, whose pieces go on the line being built after `line` of
    /// width `line_width`: with `before`, only those before the first text of the segment. The
    /// white space at the end of what is before a float hangs. Whether a float was met.
    #[inline(never)]
    fn meet_floats(
        &mut self,
        segment: &[Piece],
        line: &[Piece],
        line_width: f32,
        before: bool,
    ) -> bool {
        let empty = line.iter().all(|p| p.edge != Edge::None);
        let hanging = |pieces: &[Piece]| -> f32 {
            (pieces.iter().rev())
                .take_while(|p| p.edge != Edge::None || p.hang)
                .filter(|p| p.edge == Edge::None && !p.keep)
                .map(|p| p.width)
                .sum()
        };
        let mut width = line_width - hanging(line);
        let (mut met, mut text) = (false, false);
        for (at, p) in segment.iter().enumerate() {
            if p.edge == Edge::None {
                if before {
                    return met;
                }
                if !text {
                    (text, width) = (true, line_width);
                }
            } else if let Some(i) = self.float_marker(p) {
                met = true;
                let used = if text {
                    width - hanging(&segment[..at])
                } else {
                    width
                };
                self.meet_float(i, (text || !empty).then_some(used));
            }
            width += p.width;
        }
        met
    }

    /// [`Self::meet_floats`] for the floats after text of `segment`, which goes to the next line
    /// with its text when that does not fit beside `line`: the floats and what waited as they were
    /// before them.
    #[inline(never)]
    fn try_floats(
        &mut self,
        segment: &[Piece],
        line: &[Piece],
        line_width: f32,
    ) -> Option<Box<FloatState>> {
        if line.is_empty() || !segment.iter().any(|p| self.float_marker(p).is_some()) {
            return None;
        }
        let state = (
            self.floats.clone(),
            self.placed.clone(),
            self.waiting.clone(),
        );
        self.meet_floats(segment, line, line_width, false);
        Some(Box::new(state))
    }

    /// The indent of the line being built: `text-indent` on the lines it applies to
    /// (CSS Text 3 §9.1), else 0. Without `hanging` those are the first line of the block
    /// container and, with `each-line`, the first line after a forced break; `hanging` inverts
    /// the set.
    fn line_indent(&self) -> f32 {
        let first = self.lines.is_empty();
        let after_break = self.line_first_of_para && self.para_after_break;
        let affected = if self.indent_each_line {
            first || after_break
        } else {
            first
        };
        if affected != self.indent_hanging {
            self.indent
        } else {
            0.0
        }
    }

    /// Width of the line being built for alignment (the indent is taken off the first line).
    fn full_line_width(&self) -> f32 {
        non_negative(self.range.1 - self.range.0 - self.line_indent())
    }

    /// Available width of the line being built for breaking: the full width, or the width of a
    /// `text-wrap: balance` trial.
    fn line_width(&self) -> f32 {
        let full = self.full_line_width();
        match self.cap {
            Some(cap) if self.balancing() => full.min(non_negative(cap - self.line_indent())),
            _ => full,
        }
    }

    /// Whether the line being built is before the first forced break: `text-wrap: balance` is for
    /// those lines (as in Chromium), the ones after it are filled.
    fn balancing(&self) -> bool {
        !self.past_break
    }

    /// Left edge of the line being built (the indent is at the right end in a right-to-left
    /// block).
    fn line_x(&self) -> f32 {
        if self.rtl {
            finite(self.range.0)
        } else {
            finite(self.range.0 + self.line_indent())
        }
    }

    /// The paragraph level of the paragraph being laid out (0 without bidi text).
    fn base_level(&self) -> u8 {
        self.bidi.as_ref().map_or(0, |b| b.base)
    }

    /// The bidi level of the character at byte `offset` of the paragraph.
    fn level_at(&self, offset: usize) -> u8 {
        self.bidi.as_ref().map_or(0, |b| b.level_at(offset))
    }

    /// The end and level of the stretch of `at..hi` of the paragraph text that has one level.
    fn level_span(&self, at: usize, hi: usize) -> (usize, u8) {
        let Some(b) = &self.bidi else {
            return (hi, 0);
        };
        let level = b.level_at(at);
        let end = (at + 1..hi).find(|&i| b.level_at(i) != level).unwrap_or(hi);
        (end, level)
    }

    /// The bidi level of the edges of the element opened by `item` at paragraph offset `offset`.
    /// An element that sets up its own embedding or isolate takes the level of its content;
    /// others sit at the lower level of what is around them, so that their edges end up on the
    /// outside of their content when the line is reordered.
    fn open_edge_level(&self, item: usize, offset: usize) -> u8 {
        let Some(b) = &self.bidi else {
            return 0;
        };
        let next = b.level_at(offset);
        let sets_up = self
            .open_style(item)
            .is_some_and(|s| s.unicode_bidi != lode_css::UnicodeBidi::Normal);
        if sets_up {
            next
        } else {
            let prev = offset.checked_sub(1).map_or(b.base, |o| b.level_at(o));
            prev.min(next)
        }
    }

    /// The strut of the line being built.
    fn cur_strut(&self) -> ItemFont {
        match (self.lines.is_empty(), self.first_strut) {
            (true, Some(f)) => f,
            _ => self.strut,
        }
    }

    /// The item behind `item`, which is `items.len() + index` for the first-line style of
    /// item `index` (see the module docs).
    fn real(&self, item: usize) -> usize {
        real_item(self.items, item)
    }

    fn item_style(&self, item: usize) -> Option<&ComputedStyle> {
        text_style(self.items, item)
    }

    /// Whether `item` belongs to a drop cap (`initial-letter: <number> <integer>?` on
    /// `::first-letter`, see [`crate::first_letter`]).
    fn is_drop_cap(&self, item: usize) -> bool {
        self.item_style(item)
            .is_some_and(|s| matches!(s.initial_letter, lode_css::InitialLetter::Drop { .. }))
    }

    /// In probe mode, notes that the first line ended at paragraph offset `at` if a line is
    /// finished; true when it did.
    fn probe_hit(&mut self, at: usize) -> bool {
        if self.probe && self.cut.is_none() && !self.lines.is_empty() {
            self.cut = Some(at);
            true
        } else {
            false
        }
    }

    fn item_font(&mut self, item: usize) -> ItemFont {
        if let Some(Some(f)) = self.fonts.get(item) {
            return *f;
        }
        let f = match self.item_style(item) {
            Some(style) => {
                let base = vertical_metrics(self.text, style);
                match style.initial_letter {
                    lode_css::InitialLetter::Drop { size, .. } => self.drop_font(base, size),
                    lode_css::InitialLetter::Normal => base,
                }
            }
            None => self.cur_strut(),
        };
        if let Some(slot) = self.fonts.get_mut(item) {
            *slot = Some(f);
        }
        f
    }

    /// Makes `f`, the font of the text `item`, as high as the lines of every face that its
    /// `glyphs` are from, where its `line-height` is `normal`: a fallback face may be taller
    /// (CSS 2.1 §10.8.1 leaves it open; this is what the other engines do). `seen` is the face
    /// asked for last, with its size and extent.
    fn fit_fallback(
        &self,
        item: usize,
        glyphs: &[ShapedGlyph],
        small: bool,
        f: &mut ItemFont,
        seen: &mut Option<(FontId, f32, f32, f32)>,
    ) {
        let mut own = f.font;
        if self.vertical.is_some()
            || glyphs.iter().all(|g| g.font == own)
            || !(self.item_style(item)).is_some_and(|s| {
                // The one line of a text field or drop-down is that of its own font.
                s.line_height == LineHeight::Normal && !s.appearance.draws_native()
            })
        {
            return;
        }
        let size = if small {
            f.size * SMALL_CAPS_SCALE
        } else {
            f.size
        };
        for g in glyphs {
            if g.font == own {
                continue;
            }
            own = g.font;
            let (above, below) = match *seen {
                Some((font, at, above, below)) if font == own && at == size => (above, below),
                _ => {
                    let m = self.text.metrics(own, size);
                    let mut over = non_negative(m.line_gap) / 2.0;
                    if self.text.whole_pixels() {
                        over = over.floor();
                    }
                    let above = finite(m.ascent + over);
                    let below = finite(m.descent + non_negative(m.line_gap) - over);
                    *seen = Some((own, size, above, below));
                    (above, below)
                }
            };
            f.above = f.above.max(above);
            f.below = f.below.max(below);
        }
    }

    /// The font of a drop cap (CSS Inline Layout 3 §7.5.3): `base` (the metrics at the
    /// letter's font size) scaled so that the letter's cap height is `(size - 1)` times the
    /// used line height of the block's first line (`cur_strut`) plus the cap height of the
    /// surrounding text. Its specified or inherited `line-height` is not used; the font's
    /// ascent and descent scale with the size, and the used font size is capped at
    /// [`MAX_FONT_SIZE`] like every font size (a cap larger than that spans fewer lines).
    fn drop_font(&self, base: ItemFont, size: f32) -> ItemFont {
        let strut = self.cur_strut();
        let line = non_negative(finite(strut.line_height));
        let cap_para = measured_cap_height(self.text, strut.font, strut.size);
        let wanted = finite(finite(non_negative(finite(size - 1.0)) * line) + cap_para);
        let content = finite(base.ascent + base.descent);
        let base_cap = measured_cap_height(self.text, base.font, base.size);
        if wanted <= 0.0 || content <= 0.0 || base_cap <= 0.0 {
            return base;
        }
        let mut factor = finite(wanted / base_cap);
        if base.size > 0.0 {
            factor = finite(factor.min(MAX_FONT_SIZE / base.size));
        }
        if factor <= 0.0 || !factor.is_finite() {
            return base;
        }
        let mut f = base;
        f.size = finite(base.size * factor).min(MAX_FONT_SIZE);
        f.ascent = finite(base.ascent * factor);
        f.descent = finite(base.descent * factor);
        f.above = f.ascent;
        f.below = f.descent;
        f.line_height = finite(f.ascent + f.descent);
        f.x_height = finite(base.x_height * factor);
        f
    }

    /// Where the drop cap `item` goes on the line being finished (CSS Inline Layout 3 §7.6.1,
    /// §7.9.3), with the line's start and available width after clearing floats. With the
    /// default alphabetic alignment, under alignment matches the letter's baseline to the first
    /// line's baseline and then moves it `sink - 1` line heights down; when the size is less
    /// than the sink, over alignment puts the letter's cap height on the surrounding text's cap
    /// height instead. A cap whose top would rise above the containing block's block-start
    /// content edge moves this line (and what follows) down so its top sits at that edge; the
    /// line box itself keeps its height. A cap box overlapping a float is shifted inward or
    /// down until it clears it (§7.9.3), moving its line box with it, and the exclusion area
    /// includes the glyph outlines below the lines the cap spans (§7.5.5).
    fn place_cap(
        &mut self,
        item: usize,
        runs: &[LineRun],
        line_x: f32,
        avail: f32,
        content_width: f32,
        align: TextAlign,
    ) -> Option<(CapPlacement, f32, f32)> {
        if !self.lines.is_empty() {
            return None;
        }
        let letter = self.item_style(item)?.initial_letter;
        let lode_css::InitialLetter::Drop { size, .. } = letter else {
            return None;
        };
        let size = non_negative(finite(size));
        let sink = letter.sink_lines();
        let strut = self.cur_strut();
        let line = non_negative(finite(strut.line_height));
        let cap_para = measured_cap_height(self.text, strut.font, strut.size);
        let cf = self.item_font(item);
        let cap_letter = measured_cap_height(self.text, cf.font, cf.size);
        // The width of the cap and the bottom of its glyph ink below its baseline.
        let mut cap_width = 0.0f32;
        let mut ink_bottom: Option<f32> = None;
        for run in runs {
            if !self.is_drop_cap(run.0) {
                continue;
            }
            cap_width = finite(cap_width + run.3);
            let f = self.item_font(run.0);
            for g in run.2.iter() {
                if let Some((_, _, _, bottom)) = self.text.glyph_bounds(g.font, g.glyph_id, f.size)
                {
                    let b = finite(bottom - g.y_offset);
                    ink_bottom = Some(ink_bottom.map_or(b, |v: f32| v.max(b)));
                }
            }
        }
        let cap_width = non_negative(cap_width);
        // The root inline box's baseline on its first line: the line's actual extent above
        // the line top, which a tall inline such as an over ruby annotation can increase
        // (CSS Inline Layout 3 §7.6.1).
        let line_above = {
            let a = self.align_line(runs);
            finite(a.root_baseline - self.y)
        };
        let base = finite(self.y + line_above);
        let sink_f = sink as f32;
        let under = size >= sink_f;
        let (mut top, mut baseline) = if under {
            let baseline = finite(base + finite(finite(sink.saturating_sub(1) as f32) * line));
            (finite(baseline - cap_letter), baseline)
        } else {
            let top = finite(base - cap_para);
            (top, finite(top + cap_letter))
        };
        if top < self.block_top {
            let dy = finite(self.block_top - top);
            self.y = finite(self.y + dy);
            top = finite(top + dy);
            baseline = finite(baseline + dy);
        }
        // The exclusion area runs from the cap's top to the bottom of the lines it spans or of
        // its glyph outlines, whichever is lower.
        let lines = size.min(sink_f);
        let spanned_bottom = finite(self.y + finite(lines * line));
        let bottom =
            ink_bottom.map_or(spanned_bottom, |b| spanned_bottom.max(finite(baseline + b)));
        let height = non_negative(finite(bottom - top));
        let side = if self.rtl {
            lode_css::Float::Right
        } else {
            lode_css::Float::Left
        };
        let mut lx = finite(line_x);
        let mut av = non_negative(finite(avail));
        // Each step down moves past at least one float; the placement itself is bounded inside
        // [`Floats::place_initial`].
        for _ in 0..=self.floats.len() {
            let slack = non_negative(finite(av - content_width));
            let mut shift = match align {
                TextAlign::Right | TextAlign::WebkitRight => slack,
                TextAlign::Center | TextAlign::WebkitCenter => slack / 2.0,
                _ => 0.0,
            };
            if self.rtl && content_width > av {
                shift = finite(av - content_width);
            }
            let default_x = if self.rtl {
                finite(lx + shift + content_width - cap_width)
            } else {
                finite(lx + shift)
            };
            let (x, new_top) = self
                .floats
                .place_initial(side, default_x, top, cap_width, height);
            if (new_top - top).abs() > 1e-3 {
                let dy = finite(new_top - top);
                self.y = finite(self.y + dy);
                top = finite(top + dy);
                baseline = finite(baseline + dy);
                self.refresh_range();
                lx = self.line_x();
                av = self.full_line_width();
                continue;
            }
            if self.rtl {
                if x < default_x - 1e-3 {
                    let dx = finite(default_x - x);
                    av = non_negative(finite(av - dx));
                }
            } else if x > default_x + 1e-3 {
                let dx = finite(x - default_x);
                lx = finite(lx + dx);
                av = non_negative(finite(av - dx));
            }
            break;
        }
        Some((
            CapPlacement {
                top,
                baseline,
                height,
                under,
            },
            lx,
            av,
        ))
    }

    /// Computes the OpenType features of `item`'s style for [`Self::item_features`], once per
    /// item.
    fn load_features(&mut self, item: usize) {
        if !matches!(self.features.get(item), Some(None)) {
            return;
        }
        let f = self
            .item_style(item)
            .map_or_else(Vec::new, |s| s.font_features());
        if let Some(slot) = self.features.get_mut(item) {
            *slot = Some(f);
        }
    }

    /// The `font-variant-emoji` variant of `item`'s style (`Normal` without a style).
    fn item_emoji(&self, item: usize) -> EmojiVariant {
        self.item_style(item)
            .map_or(EmojiVariant::Normal, emoji_variant)
    }

    /// The OpenType features of `item`'s style (none without a style): borrowed once
    /// [`Self::load_features`] has computed them.
    fn item_features(&self, item: usize) -> std::borrow::Cow<'_, [FontFeatureSetting]> {
        match self.features.get(item) {
            Some(Some(f)) => std::borrow::Cow::Borrowed(f),
            _ => std::borrow::Cow::Owned(
                self.item_style(item)
                    .map_or_else(Vec::new, |s| s.font_features()),
            ),
        }
    }
}

impl<T: TextSystem> InkCache<'_, T> {
    /// The decoration lines of one fragment with a given font on `baseline`, whole px, `width`
    /// wide, shaped at `ink_size`. Where `text-decoration-skip-ink` asks for it, a line is cut
    /// around the ink of `glyphs` that crosses it.
    ///
    /// In a vertical writing mode (`vertical`) the layout is transposed (see
    /// [`crate::vertical`]): the transposed top side maps to the physical right (the line-over
    /// side) and the transposed bottom side to the physical left (the line-under side) in both
    /// `vertical-rl` and `vertical-lr` (CSS Writing Modes 4 §6.4). So the overline is on the
    /// right and the underline on the left by default. `text-underline-position: left | right`
    /// picks the physical side of the underline, aligned as for `under`, and when it puts the
    /// underline on the over side the overline moves to the under side.
    pub(crate) fn decoration_lines(
        &mut self,
        decorations: &[TextDecoration],
        (font, size): (FontId, f32),
        baseline: f32,
        glyphs: &[ShapedGlyph],
        (ink_size, width): (f32, f32),
        vertical: Option<lode_css::WritingMode>,
    ) -> Vec<DecorationLine> {
        if decorations.is_empty() || width.is_nan() || width <= 0.0 {
            return Vec::new();
        }
        let dm = self.text.decoration_metrics(font, size);
        let fm = self.text.metrics(font, size);
        let ascent = finite(fm.ascent);
        let descent = finite(fm.descent);
        let mut out = Vec::new();
        for d in decorations {
            // The places and thicknesses are those of other engines, which leave the font's own
            // to `from-font`: a tenth of the font size, and under the text half the thickness
            // (at least a pixel) from the baseline. Percentages are of 1em of this fragment's
            // font.
            let exact = match d.thickness {
                TextDecorationThickness::Auto => size / 10.0,
                TextDecorationThickness::FromFont => dm.underline_thickness,
                TextDecorationThickness::Px(v) => v.round(),
                TextDecorationThickness::Em(v) => (v * size).round(),
            };
            let exact = finite(exact).clamp(1.0, MAX_DECORATION_THICKNESS);
            let thickness = exact.floor();
            use lode_css::TextUnderlinePosition as P;
            // A given offset is added to the font's own place.
            let (auto_offset, start) = match d.underline_position {
                P::FromFont | P::FromFontLeft | P::FromFontRight => {
                    (finite(dm.underline_offset), finite(dm.underline_offset))
                }
                _ => ((exact / 2.0).ceil(), 0.0),
            };
            let line = |kind, top: f32| DecorationLine {
                kind,
                color: d.color,
                style: d.style,
                x: 0.0,
                width,
                y: finite(top.round()),
                thickness,
                second: (exact + 1.0).round(),
            };
            if d.line.underline {
                // `auto` offset: see above (a pixel below the descent for `under`). A given offset is measured from the baseline, or from the
                // descent for `under`; positive moves the line down, negative up.
                let given = match d.underline_offset {
                    TextUnderlineOffset::Auto => None,
                    TextUnderlineOffset::Px(v) => Some(v),
                    TextUnderlineOffset::Em(v) => Some(v * size),
                };
                let given =
                    given.map(|v| finite(v).clamp(-MAX_UNDERLINE_OFFSET, MAX_UNDERLINE_OFFSET));
                let top = match vertical {
                    None => {
                        let under = matches!(
                            d.underline_position,
                            P::Under | P::UnderLeft | P::UnderRight
                        );
                        match (under, given) {
                            (false, None) => baseline + auto_offset,
                            (false, Some(v)) => baseline + start + v,
                            (true, v) => baseline + descent + v.unwrap_or(0.0).floor() + 1.0,
                        }
                    }
                    Some(_) => {
                        // Physical right is the transposed top (the over side), physical left
                        // the bottom (the under side): `auto` and `under` stay on the under
                        // side, `left` and `right` pick the physical side.
                        let side_right = matches!(
                            d.underline_position,
                            P::Right | P::UnderRight | P::FromFontRight
                        );
                        // Without `from-font` it aligns against the text edge, and `auto` measures
                        // a given offset from the baseline.
                        let edge = match d.underline_position {
                            P::Auto => given.is_none(),
                            P::FromFont | P::FromFontLeft | P::FromFontRight => false,
                            _ => true,
                        };
                        if side_right {
                            if edge {
                                baseline - ascent - given.unwrap_or(0.0) - thickness
                            } else {
                                match given {
                                    Some(v) => baseline - start - v - thickness,
                                    None => baseline - auto_offset - thickness,
                                }
                            }
                        } else if edge {
                            baseline + descent + given.unwrap_or(0.0)
                        } else {
                            match given {
                                Some(v) => baseline + start + v,
                                None => baseline + auto_offset,
                            }
                        }
                    }
                };
                push_decoration(
                    &mut out,
                    d.skip_ink,
                    line(DecorationKind::Underline, top),
                    self,
                    baseline,
                    glyphs,
                    ink_size,
                );
            }
            if d.line.overline {
                let top = match vertical {
                    None => baseline - ascent - thickness,
                    Some(_) => {
                        // The over side is the right (the transposed top) in both vertical
                        // modes; an underline forced to the right (`right`) is on the over
                        // side, so the overline moves to the under side (the left).
                        let on_right = !matches!(
                            d.underline_position,
                            P::Right | P::UnderRight | P::FromFontRight
                        );
                        if on_right {
                            baseline - ascent - thickness
                        } else {
                            baseline + descent
                        }
                    }
                };
                push_decoration(
                    &mut out,
                    d.skip_ink,
                    line(DecorationKind::Overline, top),
                    self,
                    baseline,
                    glyphs,
                    ink_size,
                );
            }
            if d.line.line_through {
                let top = baseline - ascent / 3.0 - exact / 2.0;
                push_decoration(
                    &mut out,
                    d.skip_ink,
                    line(DecorationKind::LineThrough, top),
                    self,
                    baseline,
                    glyphs,
                    ink_size,
                );
            }
        }
        out
    }
}

impl<T: TextSystem> InlineContext<'_, T> {
    /// Lays out paragraph `index` of the paragraphs of the context (the index picks the paragraph
    /// of a `pretty` trial's forced break, see [`Self::force_break`]); `after_break` is true
    /// when the paragraph starts after a forced break (`text-indent: each-line`).
    fn layout_paragraph(&mut self, p: &Paragraph, index: usize, after_break: bool) {
        self.para_after_break = after_break;
        self.line_first_of_para = true;
        if p.text.is_empty() && !p.forced_end && !p.marks.iter().any(|m| m.open) {
            // Only end edges of elements opened earlier: nothing to show, no line.
            for _ in &p.marks {
                self.open.pop();
                self.shaping_open.pop();
            }
            return;
        }
        self.bidi = {
            let open: Vec<&ComputedStyle> = self
                .open
                .iter()
                .filter_map(|&i| self.open_style(i))
                .collect();
            bidi::analyze(p, self.block, &open, |item| self.open_style(item))
        };
        let cuts = break_cuts(self.text, p);
        let mut line: Vec<Piece> = std::mem::take(&mut self.carry);
        // The open elements after `line` (held outermost first): those of `self.open` and the
        // carried start edges at its start (which `self.open` does not have yet), and their end
        // edges (`clone_end`), which `box-decoration-break: clone` reserves at a soft break.
        let (mut stack, mut clone_end) = self.line_open(&line);
        let mut opening_discount = None;
        let mut line_width = line.iter().map(|p| p.width).sum::<f32>() + self.clone_start_edges();
        // The line-end trim currently available on the line being built, so checking whether a
        // segment fits does not rescan the whole line for every segment.
        let mut line_end_trim = self.trailing_line_end_trim(&p.text, &line).unwrap_or(0.0);
        let mut extra: Vec<usize> = Vec::new();
        let mut start = 0;
        // The item of a soft hyphen the line built so far ends at: shown when the line breaks.
        let mut pending_hyphen: Option<usize> = None;
        // Whether any run may break inside a word that overflows (`overflow-wrap`).
        let emergency = p
            .runs
            .iter()
            .any(|r| r.wrap && r.overflow_wrap != OverflowWrap::Normal);
        // Tabs are laid out against their position on the line, so a segment that holds one is
        // shaped again when it moves to a new line.
        let tabs = p.text.contains('\t');
        self.para_tabs = tabs;
        for (cut, &(end, mandatory)) in cuts.iter().enumerate() {
            if self.lines.len() > self.abort_after {
                return;
            }
            // A `pretty` trial breaks the line at this cut whether the segment after it fits.
            let forced = self.force_break == Some((index, cut));
            let open_before = (emergency || tabs).then(|| self.shaping_open.clone());
            let origin = finite(self.line_indent() + line_width);
            let mut segment = self.shape_segment(p, start..end, origin);
            let mut body: f32 = segment.iter().filter(|s| !s.hang).map(|s| s.width).sum();
            // A segment ending at a soft hyphen needs room for the hyphen it shows if the line
            // ends there.
            let shy_item = (!mandatory && p.is_shy_cut(end))
                .then(|| p.run_at(end - 1).map(|r| r.item))
                .flatten();
            let hyphen = shy_item.map_or(0.0, |item| self.hyphen_piece(item).width);
            // The closing punctuation that a line ending with this segment would trim: the
            // segment's own last text decides, else the line keeps the trim it already had.
            let mut segment_end_trim = self.trailing_line_end_trim(&p.text, &segment);
            let candidate_end_trim = segment_end_trim.unwrap_or(line_end_trim);
            if !self.line_floats.is_empty() {
                self.meet_floats(&segment, &line, line_width, true);
            }
            let without = if self.line_floats.is_empty() {
                None
            } else {
                self.try_floats(&segment, &line, line_width)
            };
            // An atomic inline taller than the line so far narrows the range to the floats
            // beside its taller extent: it must fit there (CSS 2.1 §9.5), else it starts a line.
            let seg_ext = if self.floats.is_empty() {
                0.0
            } else {
                self.atomic_extent(&segment)
            };
            let avail = if seg_ext > self.line_extent() {
                self.width_for_extent(seg_ext)
            } else {
                self.line_width()
            };
            // A segment of nothing but hanging spaces and tabs (a tab ends its segment, so a run
            // of spaces and tabs is several) hangs past the end of the line instead of wrapping.
            let all_hang = segment.iter().any(|s| s.hang)
                && segment
                    .iter()
                    .all(|s| s.hang || (s.edge != Edge::None && s.width == 0.0));
            // `box-decoration-break: clone`: a break here ends the fragments of the elements
            // still open, which then get their own end edges.
            let reserve = self.clone_end_edges(&stack, clone_end, &segment, &mut extra);
            let needed = line_width + body + hyphen + reserve;
            // Only inspect the new segment and cache the first edge. Rescanning a growing
            // line of small segments would make the breaker quadratic.
            let hp = self.block.hanging_punctuation;
            let first = if hp.first
                && self.lines.is_empty()
                && !line.is_empty()
                && self.clone_start_edges() == 0.0
            {
                *opening_discount.get_or_insert_with(|| {
                    hanging_widths(
                        lode_css::HangingPunctuation {
                            first: true,
                            ..Default::default()
                        },
                        &p.text,
                        &line,
                        true,
                        false,
                        false,
                        self.base_level(),
                    )
                    .0
                })
            } else {
                0.0
            };
            let available = avail + FIT_EPSILON + first;
            let fits = needed <= available
                || (reserve == 0.0
                    && hyphen == 0.0
                    && needed
                        <= available
                            + hanging_widths(
                                hp,
                                &p.text,
                                &segment,
                                false,
                                end == p.text.len() || mandatory,
                                true,
                                self.base_level(),
                            )
                            .1)
                // Line-end punctuation trimming (`allow-end` fit trimming and `trim-both`)
                // lets the line fit when the blank half of the trailing closing punctuation is
                // what makes it overflow (CSS Text 4 §8.6).
                || (hyphen == 0.0
                    && candidate_end_trim > 0.0
                    && needed - candidate_end_trim <= available);
            if !line.is_empty() && !all_hang && !fits {
                // The line breaks at the cut before this one: `text-wrap: pretty` moves that
                // break there (`None` at the start of a paragraph).
                self.last_break = cut.checked_sub(1).map(|c| (index, c));
                if let Some(state) = without {
                    (self.floats, self.placed, self.waiting) = *state;
                    self.refresh_range();
                }
                if let Some(item) = pending_hyphen.take() {
                    let h = self.hyphen_piece(item);
                    insert_hyphen(&mut line, h);
                }
                // The start edges that open the next line belong (as zero-width fragments) to
                // this one for the containing blocks of out-of-flow boxes.
                if self.track && !self.probe {
                    self.next_edges = segment
                        .iter()
                        .take_while(|p| p.edge == Edge::Open)
                        .filter_map(|p| self.relative_open(p.item))
                        .collect();
                }
                // Start edges left dangling at the end of the line move to the next one.
                line = self.finish_line(&p.text, std::mem::take(&mut line), true);
                if self.probe_hit(start) {
                    return;
                }
                line_end_trim = self.trailing_line_end_trim(&p.text, &line).unwrap_or(0.0);
                (stack, clone_end) = self.line_open(&line);
                line_width = line.iter().map(|p| p.width).sum::<f32>() + self.clone_start_edges();
                if tabs && let Some(before) = open_before.clone() {
                    self.shaping_open = before;
                    let origin = finite(self.line_indent() + line_width);
                    segment = self.shape_segment(p, start..end, origin);
                    body = segment.iter().filter(|s| !s.hang).map(|s| s.width).sum();
                    segment_end_trim = self.trailing_line_end_trim(&p.text, &segment);
                }
            }
            if seg_ext > self.line_extent() {
                self.line_ext = seg_ext;
                self.refresh_range();
            }
            // A first piece that does not fit beside the floats moves the line below them.
            if !self.floats.is_empty() && line.iter().all(|p| p.edge != Edge::None) {
                self.move_below_floats(line_width + body + hyphen + reserve);
            }
            if !self.line_floats.is_empty() {
                self.meet_floats(&segment, &line, line_width, false);
            }
            if emergency
                && let Some(open_before) = open_before
                && body - segment_end_trim.unwrap_or(0.0) > self.line_width() + FIT_EPSILON
            {
                // The word does not fit a line of its own: break it between clusters.
                if let Some(last) =
                    self.break_word(p, start..end, &mut line, &mut line_width, open_before)
                {
                    segment = last;
                    segment_end_trim = self.trailing_line_end_trim(&p.text, &segment);
                }
                line_end_trim = self.trailing_line_end_trim(&p.text, &line).unwrap_or(0.0);
                if self.cut.is_some() {
                    return;
                }
            }
            start = end;
            let full: f32 = segment.iter().map(|s| s.width).sum();
            for p in &segment {
                match p.edge {
                    Edge::Open => {
                        stack.push(p.item);
                        clone_end = finite(clone_end + self.clone_edge(p.item, false));
                    }
                    Edge::Close => {
                        if let Some(item) = stack.pop() {
                            clone_end = finite(clone_end - self.clone_edge(item, false));
                        }
                    }
                    Edge::None => {}
                }
            }
            line.append(&mut segment);
            self.spare = segment;
            line_width += full;
            // A segment with no text (only edges or hanging spaces) leaves the line's trailing
            // punctuation as the line end.
            if let Some(trim) = segment_end_trim {
                line_end_trim = trim;
            }
            pending_hyphen = shy_item;
            if forced {
                // The trial breaks a soft line here: what follows goes on the next line (the
                // hyphen of a soft hyphen at the cut is shown, as at any soft break).
                if let Some(item) = pending_hyphen.take() {
                    let h = self.hyphen_piece(item);
                    insert_hyphen(&mut line, h);
                }
                line = self.finish_line(&p.text, std::mem::take(&mut line), true);
                line_end_trim = self.trailing_line_end_trim(&p.text, &line).unwrap_or(0.0);
                (stack, clone_end) = self.line_open(&line);
                line_width = line.iter().map(|p| p.width).sum::<f32>() + self.clone_start_edges();
                self.last_break = None;
            }
            if mandatory {
                // Nothing is carried past a forced break: `line` gets an empty buffer back.
                self.forced_end = true;
                line = self.finish_line(&p.text, std::mem::take(&mut line), false);
                if self.probe_hit(end) {
                    return;
                }
                (stack, clone_end) = self.line_open(&[]);
                line_width = self.clone_start_edges();
                line_end_trim = 0.0;
                // No word moves across a forced break (`text-wrap: pretty`).
                self.last_break = None;
            }
        }
        if !line.is_empty() || p.forced_end {
            // The end of the first line shows the hyphen of a soft hyphen it ends at.
            let len = p.text.len();
            if p.soft_end
                && p.ends_at_shy()
                && let Some(item) = p.run_at(len.saturating_sub(1)).map(|r| r.item)
            {
                let h = self.hyphen_piece(item);
                insert_hyphen(&mut line, h);
            }
            self.forced_end = p.forced_end && !p.soft_end;
            self.carry = self.finish_line(&p.text, line, p.soft_end);
            if p.clear != lode_css::Clear::None {
                self.cleared = self.floats.clearance(p.clear, self.y);
                self.y = finite(self.y + self.cleared);
                self.refresh_range();
            }
            self.probe_hit(len);
        }
    }

    /// Breaks the segment `range`, which is wider than a line, at cluster boundaries that
    /// `overflow-wrap` allows (CSS Text 3 §5.5): every chunk but the last fills `line` (which holds
    /// only carried edges) and is finished as a line. Returns the pieces of the last chunk for the
    /// caller to put on the current line, or `None` (nothing changed) when no break is possible.
    /// `open_before` is the `shaping_open` state before the segment was first shaped.
    ///
    /// Chunks are chosen greedily from the widths of single clusters, so kerning between clusters
    /// is ignored when deciding where to break (the chunks themselves are shaped whole). Work is
    /// linear in the length of the word.
    fn break_word(
        &mut self,
        p: &Paragraph,
        range: Range<usize>,
        line: &mut Vec<Piece>,
        line_width: &mut f32,
        open_before: Vec<usize>,
    ) -> Option<Vec<Piece>> {
        let body_end = p.hang_start(range.start, range.end);
        let clusters = cluster_widths(self.text, p, range.start..body_end, |item| {
            let f = self.item_font(item);
            let spacing = self
                .item_style(item)
                .map_or((0.0, 0.0), |s| (s.letter_spacing, s.word_spacing));
            let atomic = self
                .atomics
                .get(item)
                .and_then(|a| a.as_ref())
                .map(|a| a.advance);
            let features = self
                .item_style(item)
                .map_or_else(Vec::new, |s| s.font_features());
            let emoji = self
                .item_style(item)
                .map_or(EmojiVariant::Normal, emoji_variant);
            (f.font, f.size, spacing, atomic, features, emoji)
        });
        let allowed: Vec<bool> = clusters.iter().map(|c| emergency_allowed(p, c.0)).collect();
        let first_avail = self.line_width();
        // The lines after the first are fitted against the range at the top of each, assuming
        // the height of the strut (an approximation: they are finished with their real ones).
        let est = {
            let s = self.cur_strut();
            finite(s.above + s.below)
        };
        let mut next_y = finite(self.y + est);
        let (mut avail, mut acc) = (first_avail, *line_width);
        let mut cuts: Vec<usize> = Vec::new();
        let (mut chunk, mut candidate, mut j) = (0usize, None, 0usize);
        while j < clusters.len() {
            if j > chunk && allowed[j] {
                candidate = Some(j);
            }
            if j > chunk
                && acc + clusters[j].1 > avail + FIT_EPSILON
                && let Some(c) = candidate
            {
                cuts.push(clusters[c].0);
                (chunk, j, acc, avail, candidate) = (c, c, 0.0, self.width_at(next_y), None);
                next_y = finite(next_y + est);
                continue;
            }
            acc = finite(acc + clusters[j].1);
            j += 1;
        }
        if cuts.is_empty() {
            return None;
        }
        self.shaping_open = open_before;
        self.overfull = true;
        let mut from = range.start;
        for cut in cuts {
            let origin = self.origin_after(line);
            line.extend(self.shape_segment(p, from..cut, origin));
            *line = self.finish_line(&p.text, std::mem::take(line), true);
            if self.probe_hit(cut) {
                return None;
            }
            from = cut;
        }
        *line_width = line.iter().map(|p| p.width).sum();
        let origin = self.origin_after(line);
        Some(self.shape_segment(p, from..range.end, origin))
    }

    /// The hyphen shown at the end of a line that breaks at a soft hyphen (CSS Text 3 §5.4.1),
    /// in the font and spacing of `item`.
    fn hyphen_piece(&mut self, item: usize) -> Piece {
        let f = self.item_font(item);
        let spacing = self
            .item_style(item)
            .map_or((0.0, 0.0), |s| (s.letter_spacing, s.word_spacing));
        let features = self
            .item_style(item)
            .map_or_else(Vec::new, |s| s.font_features());
        let (text, shaped) = hyphen_run(self.text, f.font, f.size, spacing, &features);
        Piece {
            edge: Edge::None,
            item,
            text: PieceText::Fixed(text),
            width: non_negative(shaped.width),
            glyphs: shaped.glyphs.into(),
            small: false,
            hang: false,
            keep: false,
            hung: false,
            level: self.base_level(),
            combine: None,
        }
    }

    /// Where the next piece goes on the line holding `line`, from the content edge (tab stops are
    /// measured from there; the `text-indent` of the first line counts).
    fn origin_after(&self, line: &[Piece]) -> f32 {
        finite(self.line_indent() + line.iter().map(|p| p.width).sum::<f32>())
    }

    /// Shapes `range` of the paragraph, one piece per run, splitting off
    /// trailing collapsible spaces as hanging pieces. `origin` is the distance from the content
    /// edge to where the segment starts on its line (for tab stops); each tab becomes a piece of
    /// its own with one invisible glyph.
    fn shape_segment(&mut self, p: &Paragraph, range: Range<usize>, origin: f32) -> Vec<Piece> {
        let mut x = origin;
        let body_end = p.hang_start(range.start, range.end);
        let mut pieces = std::mem::take(&mut self.spare);
        pieces.clear();
        let mut spaces = std::mem::take(&mut self.space_runs);
        // Element edges, emitted in front of the first run starting at or after their offset.
        let marks: Vec<(usize, usize, bool)> = p
            .segment_marks(range.start, range.end)
            .map(|m| (m.offset, m.item, m.open))
            .collect();
        let mut next_mark = 0;
        for (part, hang) in [(range.start..body_end, false), (body_end..range.end, true)] {
            if part.is_empty() {
                continue;
            }
            // A hanging sequence with an other space separator is preserved, not removed.
            let sep_keep = hang && p.has_space_separator(part.clone());
            // Runs are sorted and disjoint: start at the first one reaching `part`.
            let first = p.runs.partition_point(|r| r.range.end <= part.start);
            for run in p.runs[first..]
                .iter()
                .take_while(|r| r.range.start < part.end)
            {
                let lo = part.start.max(run.range.start);
                let hi = part.end.min(run.range.end);
                if lo >= hi {
                    continue;
                }
                while let Some(&(offset, item, open)) = marks.get(next_mark)
                    && offset <= lo
                {
                    let e = self.edge_piece(item, open, offset);
                    x = finite(x + e.width);
                    pieces.push(e);
                    next_mark += 1;
                }
                if run.atomic {
                    let width = self
                        .atomics
                        .get(run.item)
                        .and_then(|a| a.as_ref())
                        .map_or(0.0, |a| a.advance);
                    x = finite(x + width);
                    pieces.push(Piece {
                        edge: Edge::None,
                        item: run.item,
                        text: PieceText::Fixed(OBJECT_REPLACEMENT_STR),
                        glyphs: PieceGlyphs::default(),
                        width,
                        small: false,
                        hang,
                        keep: false,
                        hung: false,
                        level: self.level_at(lo),
                        combine: None,
                    });
                    continue;
                }
                let mut f = self.item_font(run.item);
                if run.small {
                    f.size *= SMALL_CAPS_SCALE;
                }
                let (spacing, tab) = self
                    .item_style(run.item)
                    .map_or(((0.0, 0.0), TabSize::Count(8.0)), |s| {
                        ((s.letter_spacing, s.word_spacing), s.tab_size)
                    });
                self.load_features(run.item);
                let features = self.item_features(run.item);
                let emoji = self.item_emoji(run.item);
                let tab_ctx = (self.para_tabs && p.text[lo..hi].contains('\t'))
                    .then(|| TabContext::new(self.text, f.font, f.size, spacing, &features));
                // One level at a time: a run is shaped in the direction of its level.
                let mut at = lo;
                while at < hi {
                    let (end, level) = self.level_span(at, hi);
                    // `slice.split_inclusive('\t')`, which is all of `slice` without a tab.
                    let mut rest = &p.text[at..end];
                    let mut chunk_at = at;
                    at = end;
                    while !rest.is_empty() {
                        let chunk = match tab_ctx.as_ref().and_then(|_| rest.find('\t')) {
                            Some(i) => &rest[..=i],
                            None => rest,
                        };
                        rest = &rest[chunk.len()..];
                        let body_at = chunk_at;
                        chunk_at += chunk.len();
                        let (body, is_tab) = match chunk.strip_suffix('\t') {
                            Some(b) => (b, true),
                            None => (chunk, false),
                        };
                        if !body.is_empty() {
                            // A lone space (most often the one after a word) is shaped once
                            // per item and direction: its shaping depends on nothing else.
                            let memo = (body == " " && !run.small)
                                .then(|| run.item * 2 + usize::from(level % 2 == 1));
                            if memo.is_some() && spaces.is_empty() {
                                spaces.resize(self.items.len() * 4, None);
                            }
                            let (mut glyphs, width) =
                                match memo.and_then(|k| spaces.get(k).cloned().flatten()) {
                                    Some(hit) => hit,
                                    None => {
                                        let (glyphs, width) = self.shape_cached(
                                            body,
                                            (f.font, f.size),
                                            spacing,
                                            (level % 2 == 1, &features),
                                            emoji,
                                        );
                                        if let Some(slot) = memo.and_then(|k| spaces.get_mut(k)) {
                                            *slot = Some((glyphs.copy(), width));
                                        }
                                        (glyphs, width)
                                    }
                                };
                            let mut width = non_negative(width);
                            let mut combine = None;
                            if let Some(style) = self.item_style(run.item) {
                                if self.vertical.is_some()
                                    && combine_cell(style.text_combine_upright, body)
                                    && body.len() <= MAX_COMBINED_UPRIGHT_BYTES
                                {
                                    // Tate-chu-yoko: one em along the vertical line; the run is
                                    // compressed (scaled at paint time) when wider than one em.
                                    let em = non_negative(f.size);
                                    let scale = if width > em && width > 0.0 {
                                        em / width
                                    } else {
                                        1.0
                                    };
                                    combine = Some(Combine {
                                        scale,
                                        before: 0.0,
                                        total: non_negative(width),
                                    });
                                    width = em;
                                } else {
                                    if style.text_autospace != TextAutospace::NoAutospace {
                                        width = non_negative(
                                            width
                                                + add_autospace(
                                                    body,
                                                    &mut glyphs,
                                                    f.size,
                                                    style.text_autospace,
                                                ),
                                        );
                                    }
                                    match style.text_spacing_trim {
                                        TextSpacingTrim::SpaceAll => {}
                                        TextSpacingTrim::TrimAll => {
                                            width = non_negative(
                                                width
                                                    - trim_all_punctuation(
                                                        body,
                                                        &mut glyphs,
                                                        |font| self.trims(font),
                                                    ),
                                            );
                                        }
                                        _ => {
                                            width = non_negative(
                                                width
                                                    - trim_punctuation_pairs(
                                                        body,
                                                        &mut glyphs,
                                                        |font| self.trims(font),
                                                    ),
                                            );
                                        }
                                    }
                                }
                            }
                            x = finite(x + width);
                            pieces.push(Piece {
                                edge: Edge::None,
                                item: run.item,
                                text: PieceText::Para(body_at..body_at + body.len()),
                                glyphs,
                                width,
                                small: run.small,
                                hang,
                                keep: !run.collapsible || sep_keep,
                                hung: false,
                                level,
                                combine,
                            });
                        }
                        if let (true, Some(ctx)) = (is_tab, &tab_ctx) {
                            let width = ctx.advance(tab, x);
                            x = finite(x + width);
                            pieces.push(Piece {
                                edge: Edge::None,
                                item: run.item,
                                text: PieceText::Fixed("\t"),
                                glyphs: PieceGlyphs::One(ctx.glyph(width)),
                                width,
                                small: false,
                                hang,
                                keep: !run.collapsible || sep_keep,
                                hung: false,
                                level,
                                combine: None,
                            });
                        }
                    }
                }
            }
        }
        for &(offset, item, open) in &marks[next_mark..] {
            pieces.push(self.edge_piece(item, open, offset));
        }
        self.space_runs = spaces;
        if pieces.len() > 1 {
            self.kern_seams(&p.text, &mut pieces);
        }
        pieces
    }

    /// Kerns the text pieces of a segment with the next one in another element, when both have
    /// the same font and nothing is between them (see [`seam_kern`]).
    fn kern_seams(&mut self, para: &str, pieces: &mut [Piece]) {
        let mut before: Option<usize> = None;
        for i in 0..pieces.len() {
            let piece = &pieces[i];
            if piece.edge != Edge::None {
                if piece.width != 0.0 || piece.keep {
                    before = None;
                }
                continue;
            }
            let plain = matches!(piece.text, PieceText::Para(_))
                && !piece.hang
                && piece.combine.is_none()
                && piece.level.is_multiple_of(2);
            let from = std::mem::replace(&mut before, plain.then_some(i));
            let Some(from) = from.filter(|_| plain) else {
                continue;
            };
            let (a, b) = (&pieces[from], &pieces[i]);
            if a.item == b.item || a.small != b.small || a.level != b.level {
                continue;
            }
            let (texts, items) = ((a.text.get(para), b.text.get(para)), (a.item, b.item));
            let (one, two) = (self.item_font(items.0), self.item_font(items.1));
            if (one.font, one.size) != (two.font, two.size) {
                continue;
            }
            let emoji = self.item_emoji(items.1);
            self.load_features(items.0);
            self.load_features(items.1);
            let features = self.item_features(items.1);
            let spacing =
                |i| (self.item_style(i)).map_or((0.0, 0.0), |s| (s.letter_spacing, s.word_spacing));
            if self.item_features(items.0) != features
                || self.item_emoji(items.0) != emoji
                || spacing(items.0) != spacing(items.1)
            {
                continue;
            }
            let size = if b.small {
                two.size * SMALL_CAPS_SCALE
            } else {
                two.size
            };
            let kern = seam_kern(self.text, (two.font, size), &features, emoji, texts);
            if kern != 0.0 {
                let a = &mut pieces[from];
                if let Some(last) = a.glyphs.last_mut() {
                    last.x_advance = finite(last.x_advance + kern);
                    a.width = non_negative(a.width + kern);
                }
            }
        }
    }

    /// The glyphs and width of [`shape_spaced`] through the page's [`LayoutCache`], which is
    /// keyed by the text: `body` is shaped on its own, so its shaping depends on nothing but the
    /// key's inputs. A hit shares the entry's glyphs.
    fn shape_cached(
        &self,
        body: &str,
        (font, size): (FontId, f32),
        spacing: (f32, f32),
        (rtl, features): (bool, &[FontFeatureSetting]),
        emoji: EmojiVariant,
    ) -> (PieceGlyphs, f32) {
        let Some(cache) = self.cache else {
            let shaped = shape_spaced(self.text, font, size, body, spacing, rtl, features, emoji);
            return (shaped.glyphs.into(), shaped.width);
        };
        // Hashed once for the lookup and, on a miss, the store.
        let key = cache.hash_key(
            shape_key(cache, (font, size), spacing, rtl, features, emoji),
            body,
        );
        if let Some((glyphs, width)) = cache.get_hashed(&key, body) {
            return (PieceGlyphs::Shared(glyphs), width);
        }
        let shaped = shape_spaced(self.text, font, size, body, spacing, rtl, features, emoji);
        cache.put_hashed(key, body, &shaped);
        (shaped.glyphs.into(), shaped.width)
    }

    /// The zero-text piece for the start (`open`) or end edge of an inline element.
    ///
    /// At an odd bidi level the edges swap sides: the start edge (the first one in logical
    /// order) is then the element's physical right one.
    fn edge_piece(&mut self, item: usize, open: bool, offset: usize) -> Piece {
        let aligned = |s: &ComputedStyle| s.vertical_align != VerticalAlign::Baseline;
        let (level, width, keep) = if open {
            let level = self.open_edge_level(item, offset);
            if let Some(slot) = self.open_levels.get_mut(item) {
                *slot = level;
            }
            self.shaping_open.push(item);
            let width = self
                .open_style(item)
                .map_or(0.0, |s| edge_widths(s, self.width, level % 2 == 1).0);
            (level, width, self.open_style(item).is_some_and(aligned))
        } else {
            let opener = self.shaping_open.pop();
            let level = opener
                .and_then(|i| self.open_levels.get(i).copied())
                .unwrap_or_else(|| self.base_level());
            let style = opener.and_then(|i| self.open_style(i));
            let width = style.map_or(0.0, |s| edge_widths(s, self.width, level % 2 == 1).1);
            (level, width, style.is_some_and(aligned))
        };
        Piece {
            edge: if open { Edge::Open } else { Edge::Close },
            item,
            text: PieceText::Fixed(""),
            glyphs: PieceGlyphs::default(),
            width,
            small: false,
            hang: false,
            keep,
            hung: false,
            level,
            combine: None,
        }
    }

    /// The element opened by `item` when it is `position: relative`.
    fn relative_open(&self, item: usize) -> Option<lode_dom::NodeId> {
        let s = self.open_style(item)?;
        (s.position == lode_css::Position::Relative)
            .then(|| self.open_item(item).map(|o| o.node))
            .flatten()
    }

    fn open_item(&self, item: usize) -> Option<&OpenItem> {
        match self.items.get(self.real(item)) {
            Some(InlineItem::Open(o)) => Some(o),
            _ => None,
        }
    }

    /// The innermost open `position: relative` element.
    fn relative_owner(&self) -> Option<lode_dom::NodeId> {
        self.open.iter().rev().find_map(|&i| {
            let s = self.open_style(i)?;
            (s.position == lode_css::Position::Relative)
                .then(|| self.open_item(i).map(|o| o.node))
                .flatten()
        })
    }

    /// The style of the element opened by `item`: its first-line style for a first-line item.
    fn open_style(&self, item: usize) -> Option<&ComputedStyle> {
        self.open_item(item).map(|o| {
            if item >= self.items.len() {
                o.first_line.as_deref().unwrap_or(&o.style)
            } else {
                &o.style
            }
        })
    }

    /// Whether the element opened by `item` clones its box on every line
    /// (`box-decoration-break: clone`) instead of slicing one box. Not in a bidi paragraph:
    /// the edges of a fragment would have to follow the visual order of its content, so the
    /// box is sliced there (a documented deviation).
    fn clones(&self, item: usize) -> bool {
        self.bidi.is_none()
            && self
                .open_style(item)
                .is_some_and(|s| s.box_decoration_break == lode_css::BoxDecorationBreak::Clone)
    }

    /// The width of the start (`start`) or end edge (padding + border + margin on that side)
    /// of the element opened by `item`, 0 when it slices its box (its edges exist on its first
    /// and last fragment only).
    fn clone_edge(&self, item: usize, start: bool) -> f32 {
        if !self.clones(item) {
            return 0.0;
        }
        self.open_style(item).map_or(0.0, |s| {
            let (a, b) = edge_widths(s, self.width, false);
            if start { a } else { b }
        })
    }

    /// The start edges of the elements open at the start of the line being built
    /// (`box-decoration-break: clone` gives every fragment its own start edge).
    fn clone_start_edges(&self) -> f32 {
        finite(self.open.iter().map(|&i| self.clone_edge(i, true)).sum())
    }

    /// The open elements after `line`, which starts with the carried start edges of the line
    /// before it, and their end edges (`box-decoration-break: clone`).
    fn line_open(&self, line: &[Piece]) -> (Vec<usize>, f32) {
        let mut stack = self.open.clone();
        for p in line {
            if p.edge == Edge::Open {
                stack.push(p.item);
            }
        }
        let end = finite(stack.iter().map(|&i| self.clone_edge(i, false)).sum());
        (stack, end)
    }

    /// The end edges of the elements that are still open after `pieces`, which follow the open
    /// elements `stack` (held in nesting order) of `base` (their end edges). With
    /// `box-decoration-break: clone` a line must reserve them before it can break there.
    /// `extra` is scratch space for the opens within `pieces`. Linear in `pieces`.
    fn clone_end_edges(
        &self,
        stack: &[usize],
        base: f32,
        pieces: &[Piece],
        extra: &mut Vec<usize>,
    ) -> f32 {
        let mut total = base;
        let mut depth = stack.len();
        extra.clear();
        for p in pieces {
            match p.edge {
                Edge::Open => {
                    extra.push(p.item);
                    total = finite(total + self.clone_edge(p.item, false));
                }
                Edge::Close => {
                    if let Some(item) = extra.pop() {
                        total = finite(total - self.clone_edge(item, false));
                    } else if depth > 0 {
                        depth -= 1;
                        total = finite(total - self.clone_edge(stack[depth], false));
                    }
                }
                Edge::None => {}
            }
        }
        total
    }

    /// The fragment of the element opened by item `open` on the line being finished. `x` is the left of its margin box when `first` (it starts on this line) and the
    /// line's pen start otherwise.
    fn start_box(
        &self,
        open: usize,
        x: f32,
        baseline: f32,
        before_fragment: usize,
        first: bool,
    ) -> Option<InlineBoxFragment> {
        if self.probe || self.measuring || self.box_budget.get() == 0 {
            return None;
        }
        let o = self.open_item(open)?;
        // The place of an out-of-flow box is no box.
        if o.abs.is_some() {
            return None;
        }
        let s = if open >= self.items.len() {
            o.first_line.as_ref().unwrap_or(&o.style)
        } else {
            &o.style
        };
        let bw = s.border_width;
        let has_border = [bw.top, bw.right, bw.bottom, bw.left]
            .iter()
            .any(|w| *w > 0.0);
        let outline = inline_outline(s);
        let silent = s.background_color.is_transparent()
            && !has_look(s)
            && !has_border
            && outline.is_none()
            && !hit_padding(s, self.width);
        let f = vertical_metrics(self.text, s);
        let m = self.text.metrics(f.font, f.size);
        let (ascent, descent) = (finite(m.ascent), finite(m.descent));
        let padding = EdgeSizes {
            top: resolve_lp(&s.padding.top, self.width),
            right: resolve_lp(&s.padding.right, self.width),
            bottom: resolve_lp(&s.padding.bottom, self.width),
            left: resolve_lp(&s.padding.left, self.width),
        };
        let border = EdgeSizes {
            top: non_negative(bw.top),
            right: 0.0,
            bottom: non_negative(bw.bottom),
            left: if first { non_negative(bw.left) } else { 0.0 },
        };
        let margin_left = if first {
            resolve_margin(&s.margin.left, self.width).unwrap_or(0.0)
        } else {
            0.0
        };
        let top = baseline - ascent - padding.top - border.top;
        self.box_budget.set(self.box_budget.get() - 1);
        Some(InlineBoxFragment {
            node: o.node,
            before_fragment,
            rect: Rect {
                x: finite(x + margin_left),
                y: finite(top),
                width: 0.0,
                height: finite(
                    ascent + descent + padding.top + padding.bottom + border.top + border.bottom,
                ),
            },
            above: finite(baseline - top),
            border,
            background_color: s.background_color,
            look: has_look(s).then(|| crate::InlineLook {
                style: s.clone(),
                padding,
                slice: None,
            }),
            border_color: s.border_color,
            border_style: s.border_style,
            opacity: o.alpha.clamp(0.0, 1.0),
            visible: s.visibility == lode_css::Visibility::Visible,
            hittable: s.pointer_events.hits(),
            silent,
            outline,
        })
    }

    /// Vertical placement of the content of one line (CSS 2.1 §10.8): the offset of every run's
    /// baseline from its frame's baseline, the frames (the line's baseline and one per `top` /
    /// `bottom` aligned element) and the resulting line box height. `runs` are the merged runs
    /// of the line; the elements in `self.open` are open at its start. Linear in the number of
    /// runs and open elements.
    fn align_line(&mut self, runs: &[LineRun]) -> LineAlign {
        let strut = self.cur_strut();
        let AlignBuffers {
            mut frames,
            mut start,
            runs: mut placed_runs,
        } = std::mem::take(&mut self.align_spare);
        frames.clear();
        start.clear();
        placed_runs.clear();
        let quirk = self.line_height_quirk;
        let list_item = matches!(
            self.block.display,
            lode_css::Display::ListItem | lode_css::Display::FlowRootListItem
        );
        frames.push(Frame {
            top_bottom: None,
            extent: (!quirk || list_item).then_some((strut.above, strut.below)),
            baseline: 0.0,
        });
        let root_dominant = dominant_metric(self.block, self.vertical.is_some());
        let mut stack: Vec<OpenEntry> = Vec::new();
        // The box of an inline element (CSS 2.1 §10.8.1: its `line-height` and font, even with
        // nothing in it) counts on a line that has content or a forced break; one with only edges
        // is left to the strut.
        let has_content = self.line_break
            || runs.iter().any(|r| {
                !matches!(
                    self.items.get(self.real(r.0)),
                    Some(InlineItem::Open(_) | InlineItem::Close)
                ) || r.3 > 0.0
            });
        let mut last = None;
        let mut grow =
            |frames: &mut Vec<Frame>, counts: bool, (own, frame, dy): (ItemFont, usize, f32)| {
                last = Some(own);
                if counts && let Some(f) = frames.get_mut(frame) {
                    let (a, b) = (own.above - dy, own.below + dy);
                    f.extent = Some(f.extent.map_or((a, b), |(x, y)| (x.max(a), y.max(b))));
                }
            };
        for i in 0..self.open.len() {
            let item = self.open[i];
            let placed = self.enter_element(item, &stack, &mut frames, root_dominant);
            grow(
                &mut frames,
                self.counts_on_line(item, has_content),
                placed.parent(),
            );
            start.push((placed.frame, placed.dy));
            stack.push(placed);
        }
        placed_runs.reserve(runs.len());
        let mut fallback = None;
        for (item, _, glyphs, _, small, ..) in runs {
            let (frame, dy) = match self.items.get(self.real(*item)) {
                Some(InlineItem::Open(_)) => {
                    let placed = self.enter_element(*item, &stack, &mut frames, root_dominant);
                    grow(
                        &mut frames,
                        self.counts_on_line(*item, has_content),
                        placed.parent(),
                    );
                    stack.push(placed);
                    (placed.frame, placed.dy)
                }
                Some(InlineItem::Close) => {
                    stack.pop();
                    (0, 0.0)
                }
                other => {
                    // A drop cap is left out of the line's height: it is placed as a float
                    // spanning its lines (see [`Self::finish_line`]).
                    let cap = self.is_drop_cap(*item);
                    let parent = stack.last().map_or((strut, 0, 0.0), OpenEntry::parent);
                    let parent_dominant = stack.last().map_or(root_dominant, |o| o.dominant);
                    let (own, place) = if cap {
                        (strut, place_box(&VerticalAlign::Baseline, &strut, &parent))
                    } else {
                        match (other, self.atomics.get(*item).and_then(|a| a.as_deref())) {
                            (Some(InlineItem::Atomic(a)), Some(placed)) => {
                                let mut f = strut;
                                let lh = used_line_height(self.text, &a.node.style);
                                (f.above, f.below) = (placed.above, placed.below);
                                (f.ascent, f.descent, f.line_height) =
                                    (placed.above, placed.below, lh);
                                let (place, _) = place_box_metric(
                                    &a.node.style,
                                    &f,
                                    &parent,
                                    parent_dominant,
                                    true,
                                    self.vertical.is_some(),
                                );
                                (f, place)
                            }
                            _ => {
                                let mut f = self.item_font(*item);
                                let place = place_box(&VerticalAlign::Baseline, &f, &parent);
                                self.fit_fallback(*item, glyphs, *small, &mut f, &mut fallback);
                                (f, place)
                            }
                        }
                    };
                    let (frame, dy) = match place {
                        Place::Shift(frame, dy) => (frame, dy),
                        Place::Aligned(kind) => {
                            frames.push(Frame {
                                top_bottom: Some(kind),
                                extent: None,
                                baseline: 0.0,
                            });
                            (frames.len() - 1, 0.0)
                        }
                    };
                    if let Some(f) = frames.get_mut(frame) {
                        let (a, b) = (own.above - dy, own.below + dy);
                        f.extent = Some(f.extent.map_or((a, b), |(x, y)| (x.max(a), y.max(b))));
                    }
                    (frame, dy)
                }
            };
            placed_runs.push((frame, dy));
        }
        // The line fits everything in the root frame, then grows to the tallest aligned box
        // (the extra goes below the baseline).
        let (above, below) = match frames[0].extent {
            Some(extent) => extent,
            None if self.line_break && frames[1..].iter().all(|f| f.extent.is_none()) => {
                let font = last.unwrap_or(strut);
                (font.above, font.below)
            }
            None => (0.0, 0.0),
        };
        let mut height = finite(above + below);
        for f in &frames[1..] {
            if let Some((a, b)) = f.extent {
                height = height.max(finite(a + b));
            }
        }
        let root_baseline = finite(self.y + above);
        for f in &mut frames {
            f.baseline = match (&f.top_bottom, f.extent) {
                (Some(VerticalAlign::Top), Some((a, _))) => finite(self.y + a),
                (Some(_), Some((_, b))) => finite(self.y + height - b),
                _ => root_baseline,
            };
        }
        LineAlign {
            height,
            root_baseline,
            frames,
            start,
            runs: placed_runs,
        }
    }

    /// Whether the box of the inline element of `item` counts for the height of a line, which has
    /// content or not. With the line height quirk the block and the elements on the line count
    /// only where their own text is, and an element with a border or padding at its sides.
    fn counts_on_line(&self, item: usize, has_content: bool) -> bool {
        if !self.line_height_quirk {
            return has_content;
        }
        self.open_style(item).is_some_and(|s| {
            let padding =
                resolve_lp(&s.padding.left, self.width) + resolve_lp(&s.padding.right, self.width);
            s.border_width.left + s.border_width.right + padding > 0.0
        })
    }

    /// Enters the inline element opened by item `item` inside `stack`'s top: its font and the
    /// frame and offset of its own baseline, and its own dominant baseline.
    fn enter_element(
        &self,
        item: usize,
        stack: &[OpenEntry],
        frames: &mut Vec<Frame>,
        root_dominant: Metric,
    ) -> OpenEntry {
        let Some(style) = self.open_style(item) else {
            return stack.last().copied().unwrap_or(OpenEntry {
                font: self.cur_strut(),
                frame: 0,
                dy: 0.0,
                dominant: root_dominant,
            });
        };
        let own = vertical_metrics(self.text, style);
        let parent_font = stack.last().map_or_else(|| self.cur_strut(), |o| o.font);
        let parent_frame = stack.last().map_or(0, |o| o.frame);
        let parent_dy = stack.last().map_or(0.0, |o| o.dy);
        let parent_dominant = stack.last().map_or(root_dominant, |o| o.dominant);
        let parent = (parent_font, parent_frame, parent_dy);
        let (place, dominant) = place_box_metric(
            style,
            &own,
            &parent,
            parent_dominant,
            false,
            self.vertical.is_some(),
        );
        let (frame, dy) = match place {
            Place::Shift(frame, dy) => (frame, dy),
            Place::Aligned(kind) => {
                frames.push(Frame {
                    top_bottom: Some(kind),
                    extent: None,
                    baseline: 0.0,
                });
                (frames.len() - 1, 0.0)
            }
        };
        OpenEntry {
            font: own,
            frame,
            dy,
            dominant,
        }
    }

    /// Adds the padding boxes of the line's fragments of the `position: relative` elements to
    /// their rectangles (the containing blocks of the out-of-flow boxes inside them, CSS 2.1
    /// §10.1: the bounding box of the fragments).
    fn track_containing(&mut self, boxes: &[InlineBoxFragment], spans: &[BoxSpan]) {
        for (b, sp) in boxes.iter().zip(spans) {
            let Some(s) = self.open_style(sp.item) else {
                continue;
            };
            if s.position != lode_css::Position::Relative {
                continue;
            }
            let r = Rect {
                x: finite(b.rect.x + b.border.left),
                y: finite(b.rect.y + b.border.top),
                width: non_negative(b.rect.width - b.border.left - b.border.right),
                height: non_negative(b.rect.height - b.border.top - b.border.bottom),
            };
            let rtl = s.direction == Direction::Rtl;
            match self
                .cb_index
                .get(&b.node)
                .and_then(|&i| self.cbs.get_mut(i))
            {
                Some(c) => c.last = r,
                None => {
                    self.cb_index.insert(b.node, self.cbs.len());
                    self.cbs.push(CbTrack {
                        node: b.node,
                        first: r,
                        last: r,
                        rtl,
                    });
                }
            }
        }
    }

    /// Whether `text-spacing-trim` applies to `font`: it says itself where the blank halves of its
    /// punctuation are. One that does not may draw in them (CSS Text 4 §8.4).
    fn trims(&self, font: FontId) -> bool {
        self.text.has_spacing_halves(font, self.vertical.is_some())
    }

    /// Whether `pieces` make no line: they are nothing but the edges of inline elements that take
    /// no space (CSS 2.1 §9.4.2), and markers of out-of-flow boxes.
    fn makes_no_line(&self, pieces: &[Piece]) -> bool {
        !pieces.is_empty()
            && pieces
                .iter()
                .all(|p| p.edge != Edge::None && p.width == 0.0)
    }

    /// The width `text-spacing-trim` would remove from the trailing fullwidth closing
    /// punctuation of piece `p` at the end of a line (CSS Text 4 §8.6), or `0.0` when `p` does
    /// not end in one, its style has no line-end trimming, or its face has no spacing halves.
    /// Does not change the glyphs.
    fn line_end_trim(&self, para: &str, p: &Piece) -> f32 {
        let Some(style) = self.item_style(p.item) else {
            return 0.0;
        };
        if !trims_line_end(style.text_spacing_trim) {
            return 0.0;
        }
        let text = p.text.get(para);
        let Some((off, c)) = text.char_indices().next_back() else {
            return 0.0;
        };
        if !is_fullwidth_closing(c) {
            return 0.0;
        }
        let end = off + c.len_utf8();
        let Some(g) = p
            .glyphs
            .iter()
            .rev()
            .find(|g| (g.cluster as usize) >= off && (g.cluster as usize) < end)
            .filter(|g| self.trims(g.font))
        else {
            return 0.0;
        };
        0.5 * g.x_advance.max(0.0)
    }

    /// The line-end trim of the last non-hanging text piece of `pieces`, scanning from the
    /// end; `None` when there is none (only element edges or hanging spaces). Linear in
    /// `pieces`.
    fn trailing_line_end_trim(&self, para: &str, pieces: &[Piece]) -> Option<f32> {
        for p in pieces.iter().rev() {
            if p.edge != Edge::None || p.hang || p.text.get(para).is_empty() {
                continue;
            }
            return Some(self.line_end_trim(para, p));
        }
        None
    }

    /// `text-spacing-trim`: trims the leading blank half of a fullwidth opening punctuation at
    /// the start of this line (`trim-start`, `trim-both`, and `space-first` except on the
    /// block's first line and lines after a forced break). `normal` and `punctuation` keep
    /// opening punctuation at line start full-width, and `space-all` trims nothing.
    #[inline(never)]
    fn trim_line_start_punctuation(&self, para: &str, pieces: &mut [Piece]) {
        let Some(p) = pieces
            .iter_mut()
            .find(|p| p.edge == Edge::None && !p.text.get(para).is_empty())
        else {
            return;
        };
        let Some(style) = self.item_style(p.item) else {
            return;
        };
        let allowed = match style.text_spacing_trim {
            TextSpacingTrim::TrimStart | TextSpacingTrim::TrimBoth => true,
            TextSpacingTrim::SpaceFirst => {
                !(self.lines.is_empty() || (self.line_first_of_para && self.para_after_break))
            }
            TextSpacingTrim::Normal
            | TextSpacingTrim::SpaceAll
            | TextSpacingTrim::TrimAll
            | TextSpacingTrim::Punctuation => false,
        };
        if !allowed {
            return;
        }
        let Some(c) = p.text.get(para).chars().next() else {
            return;
        };
        if !is_fullwidth_opening(c) {
            return;
        }
        if let Some(g) = p.glyphs.iter_mut().next()
            && self.trims(g.font)
        {
            let trim = trim_punctuation_glyph(g, TrimSide::Left);
            p.width = non_negative(p.width - trim);
        }
    }

    /// `text-spacing-trim` line end (CSS Text 4 §8.6): trims the trailing blank half of a
    /// fullwidth closing punctuation at the end of this line. `trim-both` always trims it;
    /// `normal`, `space-first` and `trim-start` (`allow-end`) trim it only when `overflow`, that
    /// is when the line would otherwise not fit before justification.
    #[inline(never)]
    fn trim_line_end_punctuation(&self, para: &str, pieces: &mut [Piece], overflow: bool) {
        let Some(i) = pieces
            .iter()
            .rposition(|p| p.edge == Edge::None && !p.hang && !p.text.get(para).is_empty())
        else {
            return;
        };
        let item = pieces[i].item;
        let Some(style) = self.item_style(item) else {
            return;
        };
        let trim = style.text_spacing_trim;
        let allowed = if trims_allow_end(trim) {
            overflow
        } else {
            trim == TextSpacingTrim::TrimBoth
        };
        if !allowed {
            return;
        }
        let p = &mut pieces[i];
        let text = p.text.get(para);
        let Some((off, c)) = text.char_indices().next_back() else {
            return;
        };
        if !is_fullwidth_closing(c) {
            return;
        }
        let end = off + c.len_utf8();
        if let Some(g) = p
            .glyphs
            .iter_mut()
            .rev()
            .find(|g| (g.cluster as usize) >= off && (g.cluster as usize) < end)
            .filter(|g| self.trims(g.font))
        {
            let trim = trim_punctuation_glyph(g, TrimSide::Right);
            p.width = non_negative(p.width - trim);
        }
    }

    /// Trims fullwidth punctuation pairs whose characters fall in different pieces of a line
    /// (an inline element boundary, or runs split by bidi or a tab). Pairs within one shaped
    /// run are trimmed as it is shaped. One linear pass over the line's pieces.
    #[inline(never)]
    fn trim_punctuation_across_pieces(&self, para: &str, pieces: &mut [Piece]) {
        let mut prev: Option<(usize, char, usize)> = None;
        for i in 0..pieces.len() {
            if pieces[i].edge != Edge::None {
                // A non-zero box edge between the pieces (padding, border or margin, or a
                // `vertical-align` offset) keeps them apart.
                if pieces[i].width != 0.0 || pieces[i].keep {
                    prev = None;
                }
                continue;
            }
            let text = pieces[i].text.get(para);
            let Some(first) = text.chars().next() else {
                continue;
            };
            let last = text.char_indices().next_back();
            if let Some((pi, pchar, p_off)) = prev
                && is_fullwidth_punctuation(pchar)
                && is_fullwidth_punctuation(first)
            {
                if is_fullwidth_opening(first) {
                    // Opening after any punctuation: the opening's blank left half goes.
                    let item = pieces[i].item;
                    if self
                        .item_style(item)
                        .is_some_and(|s| trims_adjacent(s.text_spacing_trim))
                    {
                        let p = &mut pieces[i];
                        if let Some(g) = p
                            .glyphs
                            .iter_mut()
                            .find(|g| g.cluster as usize == 0)
                            .filter(|g| self.trims(g.font))
                        {
                            let trim = trim_punctuation_glyph(g, TrimSide::Left);
                            p.width = non_negative(p.width - trim);
                        }
                    }
                } else {
                    // Same rule as `trim_punctuation_pairs` within one run.
                    let item = pieces[pi].item;
                    if self
                        .item_style(item)
                        .is_some_and(|s| trims_adjacent(s.text_spacing_trim))
                    {
                        let p = &mut pieces[pi];
                        let end = p_off + pchar.len_utf8();
                        if let Some(g) = p
                            .glyphs
                            .iter_mut()
                            .rev()
                            .find(|g| (g.cluster as usize) >= p_off && (g.cluster as usize) < end)
                            .filter(|g| self.trims(g.font))
                        {
                            let trim = trim_punctuation_glyph(g, TrimSide::Right);
                            p.width = non_negative(p.width - trim);
                        }
                    }
                }
            }
            if let Some((off, c)) = last {
                prev = Some((i, c, off));
            }
        }
    }

    /// Lays out the pieces of one line, which belong to the paragraph whose text is `para`. With
    /// `carry`, start edges left at the end of the line (no content follows them on it) are taken
    /// off and returned for the next line.
    fn finish_line(&mut self, para: &str, mut pieces: Vec<Piece>, carry: bool) -> Vec<Piece> {
        // Hanging spaces after the last content go; end edges after them stay.
        let last_content = pieces.iter().rposition(|p| !p.hang && p.edge == Edge::None);
        let mut index = 0;
        let mut hanging = 0.0f32;
        pieces.retain_mut(|p| {
            index += 1;
            let trailing = !last_content.is_some_and(|k| index <= k + 1);
            if p.hang && trailing && p.keep {
                // Preserved trailing spaces stay but take no part in alignment.
                hanging += p.width;
                p.hung = true;
            }
            !p.hang || !trailing || p.keep
        });
        // The returned line reuses the buffer of an earlier one.
        let mut carried = std::mem::take(&mut self.line_spare);
        if carry && let Some(k) = pieces.iter().rposition(|p| p.edge != Edge::Open) {
            carried.extend(pieces.drain(k + 1..));
        }
        // The start edge of a `position: relative` element that moves to the next line still
        // has a (zero-width) fragment here: the first one of its containing block.
        let mut dangling: Vec<lode_dom::NodeId> = std::mem::take(&mut self.next_edges);
        if self.track && !self.probe {
            dangling.extend(
                carried
                    .iter()
                    .filter(|p| p.edge == Edge::Open)
                    .filter_map(|p| self.relative_open(p.item)),
            );
        }
        let forced = std::mem::take(&mut self.forced_end);
        self.line_break = forced;
        let no_line = !self.probe && !forced && self.makes_no_line(&pieces);
        // `box-decoration-break: clone`: elements continuing from an earlier line get their own
        // start and end edges on this one, which take part in alignment and justification.
        let clone_start = self.clone_start_edges();
        let clone_end = {
            let mut extra = Vec::new();
            let (stack, base) = self.line_open(&[]);
            self.clone_end_edges(&stack, base, &pieces, &mut extra)
        };
        self.trim_punctuation_across_pieces(para, &mut pieces);
        self.trim_line_start_punctuation(para, &mut pieces);
        // `allow-end` trims a closing punctuation at the line end only when the line does not
        // otherwise fit before justification (CSS Text 4 §8.6).
        let line_end_overflow =
            pieces.iter().map(|p| p.width).sum::<f32>() + clone_start + clone_end - hanging
                > self.line_width() + FIT_EPSILON;
        self.trim_line_end_punctuation(para, &mut pieces, line_end_overflow);
        let (mut line_x, mut avail) = (self.line_x(), self.full_line_width());
        // Soft-wrapped lines follow `text-align`; the last line of the block and lines before a
        // forced break (the calls without `carry`) follow `text-align-last`.
        // `start` / `end` are the left / right side of a left-to-right block and the right / left
        // side of a right-to-left one (CSS Text 3 §6.1).
        let (start, end) = if self.rtl {
            (TextAlign::Right, TextAlign::Left)
        } else {
            (TextAlign::Left, TextAlign::Right)
        };
        let align = if carry {
            self.align
        } else {
            match self.align_last {
                TextAlignLast::Auto if self.align == TextAlign::Justify => TextAlign::Start,
                TextAlignLast::Auto => self.align,
                TextAlignLast::Left => TextAlign::Left,
                TextAlignLast::Right => TextAlign::Right,
                TextAlignLast::Start => TextAlign::Start,
                TextAlignLast::End => TextAlign::End,
                TextAlignLast::Center => TextAlign::Center,
                TextAlignLast::Justify => TextAlign::Justify,
            }
        };
        let align = match align {
            TextAlign::Start => start,
            TextAlign::End => end,
            a => a,
        };
        // Bidi: the line's pieces are reordered visually below when any of them is not at
        // level 0 or the paragraph is right to left.
        let line_bidi = self.base_level() != 0 || pieces.iter().any(|p| p.level != 0);
        if line_bidi {
            // L1: white space at the end of the line takes the paragraph level.
            let base = self.base_level();
            for p in pieces.iter_mut().rev() {
                if p.edge != Edge::None {
                    continue;
                }
                let text = p.text.get(para);
                if !text.is_empty() && text.chars().all(char::is_whitespace) {
                    p.level = base;
                } else {
                    break;
                }
            }
        }
        // `hanging-punctuation`: characters at the line's edges that stick out of the line box.
        let (hang_start, hang_end) = if hanging > 0.0 {
            (0.0, 0.0)
        } else {
            let used = pieces.iter().map(|p| p.width).sum::<f32>() + clone_start + clone_end;
            hanging_widths(
                self.block.hanging_punctuation,
                para,
                &pieces,
                self.lines.is_empty(),
                !carry,
                used > avail + FIT_EPSILON,
                self.base_level(),
            )
        };
        let hang_out = finite(hang_start + hang_end);
        self.overfull |= pieces.iter().map(|p| p.width).sum::<f32>() + clone_start + clone_end
            - hanging
            - hang_out
            > self.line_width() + FIT_EPSILON;
        if align == TextAlign::Justify {
            justify(
                &mut pieces,
                para,
                non_negative(avail - clone_start - clone_end + hang_out),
                self.justify,
                line_bidi,
            );
        }
        combine_across_elements(&mut pieces, para, |item| {
            self.item_style(item)
                .is_some_and(|s| s.text_combine_upright == TextCombineUpright::All)
        });
        // (item, text, glyphs, width, small capitals, combine scale, bidi level). The glyphs of
        // pieces at an odd level are in visual order, so those of the last piece come first.
        // Combined pieces are never merged (each is its own one-em cell).
        let mut runs: Vec<LineRun> = std::mem::take(&mut self.run_spare);
        runs.clear();
        let mut joined_glyphs = std::mem::take(&mut self.joined_spare);
        let mut i = 0;
        while i < pieces.len() {
            let (item, small, level, combine) = (
                pieces[i].item,
                pieces[i].small,
                pieces[i].level,
                pieces[i].combine,
            );
            let mut j = i + 1;
            if combine.is_none() {
                while pieces.get(j).is_some_and(|p| {
                    p.item == item && p.small == small && p.level == level && p.combine.is_none()
                }) {
                    j += 1;
                }
            }
            let group = &mut pieces[i..j];
            i = j;
            let mut width = group[0].width;
            for p in &group[1..] {
                width += p.width;
            }
            if let [one] = group {
                let text = RunText::Piece(std::mem::replace(&mut one.text, PieceText::Fixed("")));
                runs.push((
                    item,
                    text,
                    std::mem::take(&mut one.glyphs),
                    width,
                    small,
                    combine,
                    level,
                ));
                continue;
            }
            // Several pieces: their glyphs are joined with the clusters made relative to the
            // joined text, which is a range of the paragraph when the pieces are contiguous in it.
            joined_glyphs.clear();
            joined_glyphs.reserve(group.iter().map(|p| p.glyphs.len()).sum());
            let mut len = 0usize;
            let mut join = |p: &Piece, offset: usize| {
                let offset = u32::try_from(offset).unwrap_or(u32::MAX);
                joined_glyphs.extend(p.glyphs.iter().map(|g| ShapedGlyph {
                    cluster: g.cluster.saturating_add(offset),
                    ..*g
                }));
            };
            if level % 2 == 0 {
                for p in group.iter() {
                    join(p, len);
                    len += p.text.get(para).len();
                }
            } else {
                len = group.iter().map(|p| p.text.get(para).len()).sum();
                let mut offset = len;
                for p in group.iter().rev() {
                    offset -= p.text.get(para).len();
                    join(p, offset);
                }
            }
            // One copy, straight into the slice the fragment keeps.
            let glyphs = PieceGlyphs::Shared(std::sync::Arc::from(&joined_glyphs[..]));
            let contiguous = group.windows(2).all(|w| match (&w[0].text, &w[1].text) {
                (PieceText::Para(a), PieceText::Para(b)) => a.end == b.start,
                _ => false,
            });
            let text = match (&group[0].text, &group[group.len() - 1].text) {
                (PieceText::Para(a), PieceText::Para(b)) if contiguous => {
                    RunText::Piece(PieceText::Para(a.start..b.end))
                }
                _ => {
                    let mut joined = String::with_capacity(len);
                    for p in group.iter() {
                        joined.push_str(p.text.get(para));
                    }
                    RunText::Owned(joined)
                }
            };
            runs.push((item, text, glyphs, width, small, None, level));
        }
        self.joined_spare = joined_glyphs;
        pieces.clear();
        self.line_spare = pieces;
        let content_width = non_negative(finite(
            runs.iter().map(|r| r.3).sum::<f32>() + clone_start + clone_end - hanging - hang_out,
        ));
        self.last_content_width = content_width;
        self.past_break |= forced;
        // `initial-letter` (CSS Inline Layout 3 §7.5.3, §7.6.1, §7.9.3): place the cap on this
        // line before laying it out. A cap whose top would rise above the block's content edge
        // pushes this line and what follows down, and a cap clearing a float moves its line with
        // it (the line box keeps its height). A float on a later line clears the cap.
        let cap_plan = if !self.probe {
            let item = runs
                .iter()
                .find_map(|r| self.is_drop_cap(r.0).then_some(r.0));
            item.and_then(|item| self.place_cap(item, &runs, line_x, avail, content_width, align))
        } else {
            None
        };
        if let Some((_, lx, av)) = cap_plan {
            line_x = lx;
            avail = av;
        }
        let cap_plan = cap_plan.map(|(plan, _, _)| plan);
        let slack = non_negative(avail - content_width);
        let shift = match align {
            // A justified line is already full; one that could not be stretches from the start.
            TextAlign::Right | TextAlign::WebkitRight => slack,
            TextAlign::Center | TextAlign::WebkitCenter => slack / 2.0,
            _ => 0.0,
        };
        // A line that overflows starts at the start edge, which is the right one in a
        // right-to-left block.
        let shift = if self.rtl && content_width > avail {
            finite(avail - content_width)
        } else {
            shift
        };
        let align = self.align_line(&runs);
        let height = align.height;
        let baseline = align.root_baseline;
        // Preserved spaces hanging at the end of a right-to-left line are at its left (L1 gives
        // them the paragraph level): they stick out past the start of the content.
        let hang_left = if self.rtl { hanging } else { 0.0 };
        let punctuation_left = if self.base_level() % 2 == 1 {
            hang_end
        } else {
            hang_start
        };
        let mut pen = finite(line_x + shift - hang_left - punctuation_left);
        // Elements continuing from an earlier line add their start edge here
        // (`box-decoration-break: clone`; elements opened on this line get theirs from their
        // `Open` edge).
        let mut first_pen = pen;
        let mut start_at: Vec<f32> = Vec::with_capacity(self.open.len());
        for &open in &self.open {
            start_at.push(pen);
            pen = finite(pen + self.clone_edge(open, true));
        }
        // Bidi lines: the left edge of every run after the visual reordering (L2), and the
        // extent of the line's content. Runs stay in logical order below, so the bookkeeping of
        // open elements is unchanged; only their positions come from here.
        let xs: Option<Vec<f32>> = (line_bidi && runs.len() <= MAX_BIDI_RUNS_PER_LINE).then(|| {
            // A drop cap sits at the line's start edge whichever direction its own character
            // has: it is isolated from the bidi ordering of the rest of the line.
            let base_level = self.base_level();
            let levels: Vec<u8> = runs
                .iter()
                .map(|r| {
                    if self.is_drop_cap(r.0) {
                        base_level
                    } else {
                        r.6
                    }
                })
                .collect();
            let mut xs = vec![0.0; runs.len()];
            let mut x = pen;
            for i in bidi::visual_order(&levels) {
                xs[i] = x;
                x = finite(x + runs[i].3);
            }
            xs
        });
        let content = xs
            .as_ref()
            .map(|_| (pen, finite(pen + runs.iter().map(|r| r.3).sum::<f32>())));
        let mut spans: Vec<BoxSpan> = Vec::new();
        let mut fragments = Vec::with_capacity(runs.len());
        let mut atomics = Vec::new();
        // The fragments of a drop cap on the line (see `initial-letter` below).
        let mut cap_fragments: Vec<usize> = Vec::new();
        // Inline element fragments of this line (tree order), and for the elements open on it,
        // innermost last: the index in `boxes` of the fragment, when the element paints one.
        let mut boxes: Vec<InlineBoxFragment> = Vec::new();
        let mut active: Vec<Option<usize>> = Vec::new();
        for i in 0..self.open.len() {
            let open = self.open[i];
            let x = start_at.get(i).copied().unwrap_or(pen);
            let own = align.baseline(align.start.get(i).copied());
            active.push(self.start_box(open, x, own, 0, self.clones(open)).map(|b| {
                boxes.push(b);
                spans.push(BoxSpan::new(open, self.open_levels.get(open)));
                boxes.len() - 1
            }));
        }
        // `position: relative` offsets (CSS 2.1 §9.4.3), accumulated over the open elements
        // (innermost last, like `self.open`): what the content on the line is moved by. An
        // atomic inline adds its own. The offsets are applied to boxes at the end of the line.
        let cb = ContainingBlock {
            x: 0.0,
            width: self.width,
            height: self.cb_height,
            rtl: false,
            justify_items: lode_css::AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        let mut rel: Vec<(f32, f32)> = Vec::new();
        for &open in &self.open {
            let own = self.open_style(open).map_or((0.0, 0.0), |s| {
                if s.position == lode_css::Position::Relative {
                    relative_offset(s, cb)
                } else {
                    (0.0, 0.0)
                }
            });
            let top = rel.last().copied().unwrap_or((0.0, 0.0));
            rel.push((finite(top.0 + own.0), finite(top.1 + own.1)));
        }
        let mut box_offsets: Vec<(f32, f32)> = boxes
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let k = active.iter().position(|a| *a == Some(i));
                k.and_then(|k| rel.get(k).copied()).unwrap_or((0.0, 0.0))
            })
            .collect();
        for (run_index, (item, text, glyphs, width, small, combine, _)) in
            runs.drain(..).enumerate()
        {
            let base = align.baseline(align.runs.get(run_index).copied());
            if let Some(xs) = &xs {
                pen = xs[run_index];
            }
            match self.items.get(self.real(item)) {
                Some(InlineItem::Open(_)) => {
                    if let Some(abs) = self.open_item(item).and_then(|o| o.abs)
                        && !self.probe
                        && self
                            .line_floats
                            .binary_search_by_key(&abs, |f| f.abs)
                            .is_err()
                    {
                        let containing = self.relative_owner();
                        self.statics.push(StaticPos {
                            abs,
                            x: pen,
                            y: self.y,
                            height,
                            content_before: !fragments.is_empty() || !atomics.is_empty(),
                            containing,
                        });
                    }
                    self.open.push(item);
                    let own = self.open_style(item).map_or((0.0, 0.0), |s| {
                        if s.position == lode_css::Position::Relative {
                            relative_offset(s, cb)
                        } else {
                            (0.0, 0.0)
                        }
                    });
                    let top = rel.last().copied().unwrap_or((0.0, 0.0));
                    let cumulative = (finite(top.0 + own.0), finite(top.1 + own.1));
                    rel.push(cumulative);
                    active.push(
                        self.start_box(item, pen, base, fragments.len(), true)
                            .map(|b| {
                                boxes.push(b);
                                box_offsets.push(cumulative);
                                let mut span = BoxSpan::new(item, self.open_levels.get(item));
                                span.opened = Some((pen, width));
                                spans.push(span);
                                boxes.len() - 1
                            }),
                    );
                    pen = finite(pen + width);
                    continue;
                }
                Some(InlineItem::Close) => {
                    if let Some(Some(slot)) = active.last()
                        && let Some(span) = spans.get_mut(*slot)
                    {
                        span.closed = Some((pen, width));
                    }
                    if !self.open.is_empty() {
                        rel.pop();
                    }
                    if let (Some(open), Some(slot)) = (self.open.pop(), active.pop())
                        && let Some(b) = slot.and_then(|i| boxes.get_mut(i))
                        && let Some(os) = self.open_style(open)
                    {
                        let right = non_negative(os.border_width.right);
                        let pad = resolve_lp(&os.padding.right, self.width);
                        b.border.right = right;
                        b.rect.width = finite(pen + pad + right - b.rect.x);
                    }
                    pen = finite(pen + width);
                    continue;
                }
                _ => {}
            }
            let Some(InlineItem::Text {
                node,
                option_selected,
                ..
            }) = self.items.get(self.real(item))
            else {
                if self.probe {
                    continue;
                }
                if self.measuring {
                    pen = finite(pen + width);
                    continue;
                }
                if let Some(mut placed) = self.atomics.get_mut(item).and_then(Option::take) {
                    let (mut dx, mut dy) = rel.last().copied().unwrap_or((0.0, 0.0));
                    if placed.layout.style.position == lode_css::Position::Relative {
                        let own = relative_offset(&placed.layout.style, cb);
                        (dx, dy) = (finite(dx + own.0), finite(dy + own.1));
                    }
                    let (dx, dy) = (finite(pen + dx), finite(base - placed.above + dy));
                    translate(&mut placed.layout, dx, dy);
                    if self.track {
                        self.moved.push(MovedAtomic {
                            item,
                            dx,
                            dy,
                            containing: self.relative_owner(),
                        });
                    }
                    atomics.push(AtomicInline {
                        before_fragment: fragments.len(),
                        layout: placed.layout,
                    });
                }
                pen = finite(pen + width);
                continue;
            };
            let Some(style) = text_style(self.items, item) else {
                continue;
            };
            let f = self.item_font(item);
            if self.is_drop_cap(item) {
                cap_fragments.push(fragments.len());
            }
            let base = finite(
                base + crate::text_system::position_shift(self.text, f.font, style).unwrap_or(0.),
            );
            let ink_size = if small {
                f.size * SMALL_CAPS_SCALE
            } else {
                f.size
            };
            let decorations = self.ink.decoration_lines(
                &style.text_decorations,
                (f.font, f.size),
                base,
                &glyphs,
                (ink_size, width),
                self.vertical,
            );
            let text = text.get(para);
            let emphasis = match self.vertical {
                None => crate::emphasis::marks(
                    self.text,
                    style,
                    text,
                    &glyphs,
                    Point { x: pen, y: base },
                    (f.size, f.ascent, f.descent),
                ),
                Some(_) => crate::emphasis::marks_vertical(
                    self.text,
                    style,
                    text,
                    &glyphs,
                    Point { x: pen, y: base },
                    (f.size, f.ascent, f.descent),
                ),
            };
            let vertical = self.vertical.map(|_| crate::VerticalText {
                upright: if combine.is_some() {
                    vec![true; glyphs.len()].into()
                } else {
                    crate::vertical::upright_glyphs(text, &glyphs, style.text_orientation)
                },
                center: 0.0,
                combined: combine.map(|c| c.scale),
                combined_cell: combine.map_or((0.0, 0.0), |c| (c.before, c.total)),
            });
            let (stroke_width, stroke_color) = style.used_text_stroke();
            let mut fragment = TextFragment {
                node: *node,
                text: std::sync::Arc::from(text),
                font: f.font,
                font_size: if small {
                    f.size * SMALL_CAPS_SCALE
                } else {
                    f.size
                },
                color: style.text_fill_color(),
                stroke_width,
                stroke_color,
                paint_order: style.paint_order,
                font_palette: style.font_palette_resolved.clone(),
                origin: Point { x: pen, y: base },
                glyphs: glyphs.into_shared(),
                width,
                decorations,
                shadows: crate::fragment_shadows(style),
                opacity: style.opacity.clamp(0.0, 1.0),
                visible: style.visibility == lode_css::Visibility::Visible,
                hittable: style.pointer_events.hits(),
                skew: style.synthetic_skew(),
                emphasis: emphasis.map(Box::new),
                selection: None,
                find: Vec::new(),
                custom: None,
                option_selected: *option_selected,
                option_hovered: false,
                vertical,
            };
            if let Some(&(dx, dy)) = rel.last()
                && (dx != 0.0 || dy != 0.0)
            {
                crate::coords::shift_fragment(&mut fragment, dx, dy);
            }
            fragments.push(fragment);
            pen = finite(pen + width);
        }
        self.run_spare = runs;
        self.align_spare = AlignBuffers {
            frames: align.frames,
            start: align.start,
            runs: align.runs,
        };
        // Elements still open continue on the next line: their fragment ends here, without an
        // end edge (`box-decoration-break: slice`), or after their own end edge (`clone`,
        // innermost first).
        for i in (0..self.open.len()).rev() {
            let open = self.open[i];
            let end = pen;
            let edge = self.clone_edge(open, false);
            pen = finite(pen + edge);
            let Some(slot) = active.get(i).copied().flatten() else {
                continue;
            };
            if let Some(os) = self.open_style(open)
                && self.clones(open)
            {
                // The fragment ends after its padding and border; the right margin stays
                // outside its border box (as on the closing fragment).
                let margin = resolve_margin(&os.margin.right, self.width).unwrap_or(0.0);
                if let Some(b) = boxes.get_mut(slot) {
                    b.rect.width = finite(pen - margin - b.rect.x);
                    b.border.right = non_negative(os.border_width.right);
                }
                if let Some(sp) = spans.get_mut(slot) {
                    sp.closed = Some((end, finite(pen - end)));
                }
            } else if let Some(b) = boxes.get_mut(slot) {
                b.rect.width = finite(pen - b.rect.x);
            }
        }
        // Bidi lines: the inline boxes span their own edges (and the line's content where an
        // edge is on another line), on the sides their direction gives them. A box whose
        // content is split visually by the reordering is drawn as one rectangle over its extent.
        if let Some((lo, hi)) = content {
            for (b, sp) in boxes.iter_mut().zip(&spans) {
                let Some(os) = self.open_style(sp.item) else {
                    continue;
                };
                let margin = |m| resolve_margin(m, self.width).unwrap_or(0.0);
                let (ml, mr) = (margin(&os.margin.left), margin(&os.margin.right));
                let bw = os.border_width;
                let (left, right);
                if sp.rtl {
                    right = sp.opened.map_or(hi, |(x, w)| x + w - mr);
                    left = sp.closed.map_or(lo, |(x, _)| x + ml);
                    b.border.right = if sp.opened.is_some() {
                        non_negative(bw.right)
                    } else {
                        0.0
                    };
                    b.border.left = if sp.closed.is_some() {
                        non_negative(bw.left)
                    } else {
                        0.0
                    };
                } else {
                    left = sp.opened.map_or(lo, |(x, _)| x + ml);
                    right = sp.closed.map_or(hi, |(x, w)| x + w - mr);
                    b.border.left = if sp.opened.is_some() {
                        non_negative(bw.left)
                    } else {
                        0.0
                    };
                    b.border.right = if sp.closed.is_some() {
                        non_negative(bw.right)
                    } else {
                        0.0
                    };
                }
                b.rect.x = finite(left);
                b.rect.width = finite(right - left);
            }
            first_pen = lo;
            pen = hi;
        }
        for (b, &(dx, dy)) in boxes.iter_mut().zip(&box_offsets) {
            b.rect.x = finite(b.rect.x + dx);
            b.rect.y = finite(b.rect.y + dy);
        }
        // `initial-letter` (CSS Inline Layout 3 §7.6.1): the cap's fragments were placed on
        // this line's baseline, so move them to the baseline `place_cap` chose (above a
        // raised line or down in a sunken one) and exclude the following lines beside its
        // box like a left float. It was left out of the line's height (see
        // [`Self::align_line`]); the float is local to this inline formatting context.
        if let (Some(&first), Some(plan)) = (cap_fragments.first(), cap_plan.as_ref())
            && let Some(f) = fragments.get(first)
        {
            let mut cap_left = f.origin.x;
            let mut cap_right = finite(f.origin.x + f.width);
            for &i in &cap_fragments {
                if let Some(fr) = fragments.get(i) {
                    cap_left = cap_left.min(fr.origin.x);
                    cap_right = cap_right.max(finite(fr.origin.x + fr.width));
                }
            }
            let cap_x = finite(cap_left);
            let cap_y = f.origin.y;
            let dy = finite(plan.baseline - cap_y);
            let cap_width = non_negative(finite(cap_right - cap_left));
            for &i in &cap_fragments {
                if let Some(fr) = fragments.get_mut(i) {
                    fr.origin.y = finite(fr.origin.y + dy);
                }
            }
            // In `vertical-lr` the transposed block axis runs opposite to the glyph cross axis
            // within a column, so an under-aligned cap's baseline shift would turn back toward
            // the block start; reflect it onto the sink-th column's baseline instead.
            if plan.under && self.vertical == Some(lode_css::WritingMode::VerticalLr) {
                let mirror = finite(2.0 * align.root_baseline);
                for &i in &cap_fragments {
                    if let Some(fr) = fragments.get_mut(i) {
                        fr.origin.y = finite(mirror - fr.origin.y);
                    }
                }
            }
            let side = if self.rtl {
                lode_css::Float::Right
            } else {
                lode_css::Float::Left
            };
            let exclusion = InitialExclusion {
                side,
                x: cap_x,
                top: plan.top,
                width: cap_width,
                bottom: finite(plan.top + plan.height),
            };
            if self.floats.add_initial(exclusion) {
                self.initials.push(exclusion);
                self.initial_cap = Some((side, exclusion.bottom));
            }
        }
        if no_line {
            for (b, &(_, dy)) in boxes.iter_mut().zip(&box_offsets) {
                (b.rect.y, b.rect.height) = (finite(self.y + dy), 0.0);
            }
        }
        if self.track && !self.probe {
            self.track_containing(&boxes, &spans);
            let own = rel.last().copied().unwrap_or((0.0, 0.0));
            for node in dangling {
                if !self.cb_index.contains_key(&node) {
                    let r = Rect {
                        x: finite(pen + own.0),
                        y: finite(self.y + own.1),
                        width: 0.0,
                        height,
                    };
                    self.cb_index.insert(node, self.cbs.len());
                    self.cbs.push(CbTrack {
                        node,
                        first: r,
                        last: r,
                        rtl: self.rtl,
                    });
                }
            }
        }
        // The background of the `::first-line` wrapper: an inline box around the whole line.
        if self.lines.is_empty()
            && !self.probe
            && let Some(fl) = self.first_line
            && (!fl.style.background_color.is_transparent()
                || !fl.style.background_image.is_empty())
            && pen > first_pen
        {
            let f = vertical_metrics(self.text, &fl.style);
            boxes.insert(
                0,
                InlineBoxFragment {
                    node: fl.node,
                    before_fragment: 0,
                    rect: Rect {
                        x: first_pen,
                        y: finite(baseline - f.ascent),
                        width: finite(pen - first_pen),
                        height: finite(f.ascent + f.descent),
                    },
                    above: finite(f.ascent),
                    border: EdgeSizes::default(),
                    background_color: fl.style.background_color,
                    look: (!fl.style.background_image.is_empty() || has_url(&fl.style)).then(
                        || crate::InlineLook {
                            style: lode_css::SharedStyle::new(fl.style.clone()),
                            padding: EdgeSizes::default(),
                            slice: None,
                        },
                    ),
                    border_color: fl.style.border_color,
                    border_style: fl.style.border_style,
                    opacity: 1.0,
                    visible: fl.style.visibility == lode_css::Visibility::Visible,
                    hittable: fl.style.pointer_events.hits(),
                    silent: false,
                    outline: None,
                },
            );
        }
        if let Some(style) = self.ellipsis {
            let cx = Ellipsis {
                text: self.text,
                style,
                rtl: self.rtl,
                forced_marker: None,
                fallback: self.items.iter().find_map(|i| match i {
                    InlineItem::Text { node, .. } => Some(*node),
                    _ => None,
                }),
            };
            apply_ellipsis(
                &cx,
                (line_x, avail, baseline),
                &mut fragments,
                &mut atomics,
                &mut boxes,
            );
        }
        // One without a width shows nothing, but scripts read where it is.
        for b in boxes.iter_mut().filter(|b| b.rect.width <= 0.0) {
            (b.rect.width, b.silent) = (0.0, true);
        }
        if no_line {
            self.place_waiting();
            return carried;
        }
        self.line_first_of_para = false;
        self.cleared = 0.0;
        self.lines.push(LineBox {
            rect: Rect {
                x: line_x,
                y: self.y,
                width: avail,
                height,
            },
            baseline,
            vertical: false,
            fragments,
            atomics,
            inline_boxes: boxes,
        });
        self.y = finite(self.y + height);
        self.line_ext = 0.0;
        self.refresh_range();
        self.place_waiting();
        carried
    }
}

fn has_url(s: &ComputedStyle) -> bool {
    s.background_urls.iter().any(Option::is_some)
}

/// Whether `s` sets a `border-image` source that paints (a gradient or an image reference).
pub(crate) fn has_border_image(s: &ComputedStyle) -> bool {
    s.border_image.source.is_some() || s.border_image.source_url.is_some()
}

/// Whether an inline element with the style `s` needs an [`crate::InlineLook`].
fn has_look(s: &ComputedStyle) -> bool {
    !s.background_image.is_empty()
        || has_url(s)
        || has_border_image(s)
        || s.border_radius != lode_css::BorderRadius::ZERO
        || !s.box_shadow.is_empty()
        || !s.mask.is_empty()
        || s.clip_path.is_some()
}

/// Gives the fragments of each inline element that is cut over several lines their place in the
/// whole ([`crate::InlineLook::slice`]).
fn join_slices(lines: &mut [LineBox]) {
    let sliced = |b: &InlineBoxFragment| {
        b.look
            .as_ref()
            .is_some_and(|l| l.style.box_decoration_break == lode_css::BoxDecorationBreak::Slice)
    };
    let mut widths: lode_dom::NodeMap<(usize, f32)> = Default::default();
    for b in lines.iter().flat_map(|l| &l.inline_boxes) {
        if sliced(b) {
            let (n, w) = widths.entry(b.node).or_default();
            *n += 1;
            *w = finite(*w + b.rect.width);
        }
    }
    widths.retain(|_, (n, _)| *n > 1);
    if widths.is_empty() {
        return;
    }
    let mut before: lode_dom::NodeMap<f32> = Default::default();
    for b in lines.iter_mut().flat_map(|l| &mut l.inline_boxes) {
        if sliced(b)
            && let Some(&(_, all)) = widths.get(&b.node)
            && let Some(look) = &mut b.look
        {
            let at = before.entry(b.node).or_default();
            let left = if look.style.direction == Direction::Rtl {
                finite(all - *at - b.rect.width)
            } else {
                *at
            };
            look.slice = Some((left, all));
            *at = finite(*at + b.rect.width);
        }
    }
}

/// Text hit regions exclude padding. Keep the inline fragment for the extra
/// target area even if the element has no background or border.
fn hit_padding(s: &ComputedStyle, width: f32) -> bool {
    let p = &s.padding;
    s.pointer_events.hits()
        && s.visibility == lode_css::Visibility::Visible
        && [&p.left, &p.right, &p.top, &p.bottom]
            .iter()
            .any(|v| resolve_lp(v, width) > 0.0)
}

/// The outline an inline element paints around each fragment, if it has a visible one.
fn inline_outline(s: &ComputedStyle) -> Option<crate::InlineOutline> {
    let (width, style, color) = s.used_outline()?;
    Some(crate::InlineOutline {
        width,
        offset: s.outline_offset,
        style,
        color,
        radius: s.border_radius.clone(),
        corner_shape: s.corner_shape,
    })
}

/// A merged run of a line: `(item, text, glyphs, width, small capitals, combine scale, bidi level)`.
type LineRun = (usize, RunText, PieceGlyphs, f32, bool, Option<Combine>, u8);

/// The text of a [`LineRun`]: that of its only piece, or of several pieces that are not one range
/// of the paragraph, joined.
enum RunText {
    Piece(PieceText),
    Owned(String),
}

impl RunText {
    fn get<'s>(&'s self, para: &'s str) -> &'s str {
        match self {
            RunText::Piece(t) => t.get(para),
            RunText::Owned(s) => s,
        }
    }
}

/// Where the edges of an inline box that paints are on a reordered line (see
/// [`InlineContext::finish_line`]): `(left, width)` of its start and end edge pieces when they
/// are on the line.
#[derive(Debug, Clone, Copy)]
struct BoxSpan {
    /// The `Open` item of the element.
    item: usize,
    opened: Option<(f32, f32)>,
    closed: Option<(f32, f32)>,
    /// The edges are at an odd bidi level: the start edge is the right one.
    rtl: bool,
}

impl BoxSpan {
    fn new(item: usize, level: Option<&u8>) -> BoxSpan {
        BoxSpan {
            item,
            opened: None,
            closed: None,
            rtl: level.is_some_and(|l| l % 2 == 1),
        }
    }
}

/// A reference frame of a line for `vertical-align` offsets: the line's baseline (frame 0) or the
/// `top` / `bottom` aligned element whose content is positioned relative to it.
#[derive(Debug)]
struct Frame {
    /// `Top` or `Bottom` for an aligned element, `None` for the root frame.
    top_bottom: Option<VerticalAlign>,
    /// Extent above and below the frame's baseline of the boxes in it, once it has any.
    extent: Option<(f32, f32)>,
    /// Absolute y of the frame's baseline.
    baseline: f32,
}

/// The buffers of a [`LineAlign`], kept emptied between lines for the next one (see
/// [`InlineContext::align_line`]).
#[derive(Default)]
struct AlignBuffers {
    frames: Vec<Frame>,
    start: Vec<(usize, f32)>,
    runs: Vec<(usize, f32)>,
}

/// The block-axis placement of a drop cap (`initial-letter`) on its first line, in absolute
/// coordinates (CSS Inline Layout 3 §7.5.3, §7.6.1).
struct CapPlacement {
    /// The top of the letter's cap height (its over alignment point).
    top: f32,
    /// The letter's alphabetic baseline (its under alignment point).
    baseline: f32,
    /// The height of the exclusion area below `top`.
    height: f32,
    /// Whether the cap is positioned by its under alignment (otherwise its over alignment).
    under: bool,
}

/// The result of [`InlineContext::align_line`].
struct LineAlign {
    height: f32,
    root_baseline: f32,
    frames: Vec<Frame>,
    /// (frame, offset) of the elements open at the start of the line.
    start: Vec<(usize, f32)>,
    /// (frame, offset) of every run of the line (for `Open` runs: of the element).
    runs: Vec<(usize, f32)>,
}

impl LineAlign {
    /// Absolute baseline of a (frame, offset below the frame's baseline) placement.
    fn baseline(&self, placed: Option<(usize, f32)>) -> f32 {
        let (frame, dy) = placed.unwrap_or((0, 0.0));
        let base = self
            .frames
            .get(frame)
            .map_or(self.root_baseline, |f| f.baseline);
        finite(base + dy)
    }
}

enum Place {
    /// In a frame, `dy` px below its baseline.
    Shift(usize, f32),
    /// `top` / `bottom`: a new frame, aligned with the line box edge.
    Aligned(VerticalAlign),
}

/// An inline element open on a line: its font, frame, baseline offset and the dominant
/// baseline (`alignment-baseline` / `dominant-baseline`) that its contents align to.
#[derive(Copy, Clone)]
struct OpenEntry {
    font: ItemFont,
    frame: usize,
    dy: f32,
    dominant: Metric,
}

impl OpenEntry {
    /// The `(font, frame, offset)` of its baseline, the parent of the boxes inside it.
    fn parent(&self) -> (ItemFont, usize, f32) {
        (self.font, self.frame, self.dy)
    }
}

/// A `<baseline-metric>` (CSS Inline Layout 3 §4.1) of `alignment-baseline` or
/// `dominant-baseline`, mapped onto the font metrics of [`ItemFont`]. The engine approximates
/// the baselines a font does not expose: `mathematical` uses the x-middle baseline and
/// `central` the midpoint of the content area; `hanging` uses the §A.2 fallback of 0.6em.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Metric {
    Alphabetic,
    TextBottom,
    Ideographic,
    Middle,
    Central,
    Mathematical,
    Hanging,
    TextTop,
}

impl Metric {
    /// The metric of `dominant-baseline: value` (CSS Inline Layout 3 §4.1). `auto` is
    /// `alphabetic` in horizontal writing modes and with `text-orientation: sideways`, and
    /// `central` in vertical writing modes otherwise (the engine's inline layout uses the
    /// writing mode's block axis as its y axis, so the approximation is the same).
    fn dominant(value: lode_css::DominantBaseline, vertical: bool, sideways: bool) -> Self {
        use lode_css::DominantBaseline as D;
        match value {
            D::Auto if vertical && !sideways => Metric::Central,
            D::Auto | D::Alphabetic => Metric::Alphabetic,
            D::TextBottom => Metric::TextBottom,
            D::Ideographic => Metric::Ideographic,
            D::Middle => Metric::Middle,
            D::Central => Metric::Central,
            D::Mathematical => Metric::Mathematical,
            D::Hanging => Metric::Hanging,
            D::TextTop => Metric::TextTop,
        }
    }

    /// The metric of `alignment-baseline: value`, `None` for `baseline` (which uses the
    /// dominant baseline of the parent).
    fn alignment(value: lode_css::AlignmentBaseline) -> Option<Self> {
        use lode_css::AlignmentBaseline as A;
        Some(match value {
            A::Baseline => return None,
            A::TextBottom => Metric::TextBottom,
            A::Alphabetic => Metric::Alphabetic,
            A::Ideographic => Metric::Ideographic,
            A::Middle => Metric::Middle,
            A::Central => Metric::Central,
            A::Mathematical => Metric::Mathematical,
            A::Hanging => Metric::Hanging,
            A::TextTop => Metric::TextTop,
        })
    }
}

/// The dominant baseline of a box with `style` in a `vertical` writing mode.
fn dominant_metric(style: &ComputedStyle, vertical: bool) -> Metric {
    Metric::dominant(
        style.dominant_baseline,
        vertical,
        style.text_orientation == lode_css::TextOrientation::Sideways,
    )
}

/// The offset in px (y-down) that aligns `own`'s `metric` baseline with `parent`'s same
/// baseline. With `atomic`, `own`'s baselines are synthesized from its margin box (CSS Inline
/// Layout 3 §A.3); otherwise they come from its font metrics.
fn metric_shift(metric: Metric, own: &ItemFont, parent: &ItemFont, atomic: bool) -> f32 {
    match metric {
        Metric::Alphabetic => 0.0,
        Metric::TextTop => own.ascent - parent.ascent,
        Metric::TextBottom => parent.descent - own.descent,
        Metric::Middle | Metric::Mathematical => {
            // x-middle: halfway between the alphabetic and x-height baselines. A
            // mathematical baseline has no metric table here and uses it too (an atomic
            // inline's x-middle is the centre of its margin box).
            if atomic {
                -parent.x_height / 2.0 - (own.below - own.above) / 2.0
            } else {
                (own.x_height - parent.x_height) / 2.0
            }
        }
        Metric::Central => {
            // Halfway between the ideographic over and under baselines, approximated by
            // the midpoint of the content area (the margin box for an atomic inline).
            let (over, under) = if atomic {
                (own.above, own.below)
            } else {
                (own.ascent, own.descent)
            };
            ((parent.descent - parent.ascent) - (under - over)) / 2.0
        }
        Metric::Hanging => {
            // The §A.2 fallback is 0.6em above the alphabetic baseline; an atomic
            // inline's hanging baseline is at its margin box top.
            if atomic {
                own.above - 0.6 * parent.size
            } else {
                0.6 * (own.size - parent.size)
            }
        }
        Metric::Ideographic => {
            // The ideographic-under baseline falls back to text-under (descent).
            if atomic {
                parent.descent - own.below
            } else {
                parent.descent - own.descent
            }
        }
    }
}

/// The placement of an inline box (`atomic` false) or atomic inline (`atomic` true) with
/// `style` and metrics `own` in `parent`, whose dominant baseline is `parent_dominant`.
/// Returns the placement and the box's own dominant baseline (for its contents).
///
/// Deviation: `vertical-align` is not expanded into the `alignment-baseline` and
/// `baseline-shift` longhands, so an explicit `alignment-baseline` overrides a
/// `vertical-align` keyword. Its `top` / `bottom` still align with the line box, its `sub` /
/// `super` and length / percentage still shift after the baseline alignment, and while
/// `alignment-baseline` is `baseline` its `text-top`, `text-bottom` and `middle` keywords
/// keep their CSS 2.1 offsets whatever the parent's dominant baseline is; `vertical-align:
/// baseline` (and `sub` / `super` / lengths) align the box's dominant baseline with the
/// parent's dominant baseline.
fn place_box_metric(
    style: &ComputedStyle,
    own: &ItemFont,
    parent: &(ItemFont, usize, f32),
    parent_dominant: Metric,
    atomic: bool,
    vertical: bool,
) -> (Place, Metric) {
    let (pf, frame, pdy) = parent;
    let dominant = dominant_metric(style, vertical);
    let va = &style.vertical_align;
    // Line-relative `top` / `bottom` align with the line box, not a baseline.
    if matches!(va, VerticalAlign::Top | VerticalAlign::Bottom) {
        return (Place::Aligned(va.clone()), dominant);
    }
    let explicit = Metric::alignment(style.alignment_baseline);
    let mut shift = match (explicit, va) {
        // `alignment-baseline: baseline`: `vertical-align` chooses the alignment. Its
        // baseline keywords are offsets from the parent's content area (CSS 2.1 §10.8.1),
        // independent of the parent's dominant baseline.
        (None, VerticalAlign::TextTop) => own.ascent - pf.ascent,
        (None, VerticalAlign::TextBottom) => pf.descent - own.descent,
        (None, VerticalAlign::Middle) => -pf.x_height / 2.0 - (own.below - own.above) / 2.0,
        // `vertical-align: baseline` (and `sub` / `super` / a length) align the box's
        // dominant baseline with the parent's dominant baseline.
        (None, _) => metric_shift(parent_dominant, own, pf, atomic),
        (Some(metric), _) => metric_shift(metric, own, pf, atomic),
    };
    match *va {
        VerticalAlign::Sub => shift += sub_shift(pf.size),
        VerticalAlign::Super => shift -= super_shift(pf.size),
        VerticalAlign::Length(ref lp) => {
            shift -= match *lp {
                LengthPercentage::Px(px) => px,
                LengthPercentage::Percent(p) => p / 100.0 * own.line_height,
                LengthPercentage::Calc(ref c) => c.resolve(own.line_height),
            };
        }
        _ => {}
    }
    (Place::Shift(*frame, finite(pdy + finite(shift))), dominant)
}

/// How far `sub` lowers the baseline in a parent of the font size `size`, as other engines do.
fn sub_shift(size: f32) -> f32 {
    size / 5.0 + 1.0
}

/// How far `super` raises the baseline.
fn super_shift(size: f32) -> f32 {
    size / 3.0 + 1.0
}

/// Where a box with metrics `own` and `vertical-align: va` goes inside `parent` (its font, frame
/// and baseline offset in that frame). Offsets are y-down: positive lowers the box.
fn place_box(va: &VerticalAlign, own: &ItemFont, parent: &(ItemFont, usize, f32)) -> Place {
    let (pf, frame, pdy) = parent;
    let shift = match *va {
        VerticalAlign::Top | VerticalAlign::Bottom => return Place::Aligned(va.clone()),
        VerticalAlign::Baseline => 0.0,
        VerticalAlign::Sub => sub_shift(pf.size),
        VerticalAlign::Super => -super_shift(pf.size),
        VerticalAlign::TextTop => own.ascent - pf.ascent,
        VerticalAlign::TextBottom => pf.descent - own.descent,
        VerticalAlign::Middle => -pf.x_height / 2.0 - (own.below - own.above) / 2.0,
        VerticalAlign::Length(ref lp) => -match *lp {
            LengthPercentage::Px(px) => px,
            LengthPercentage::Percent(p) => p / 100.0 * own.line_height,
            LengthPercentage::Calc(ref c) => c.resolve(own.line_height),
        },
    };
    Place::Shift(*frame, finite(pdy + finite(shift)))
}

/// The largest tab stop distance in px. `tab-size` is already clamped to 1e7 (px or spaces) when
/// computed; a count times a wide space advance is clamped to this again. Placing a tab is a
/// division and a remainder, so it costs the same however large the value is.
pub(crate) const MAX_TAB_STOP: f32 = 1e7;

/// What a tab needs from its run's font: the advance of U+0020 (with `letter-spacing` and
/// `word-spacing`) and an
/// invisible glyph to carry the tab's width.
pub(crate) struct TabContext {
    space: f32,
    glyph: ShapedGlyph,
}

impl TabContext {
    pub(crate) fn new<T: TextSystem>(
        text: &T,
        font: FontId,
        size: f32,
        spacing: (f32, f32),
        features: &[FontFeatureSetting],
    ) -> Self {
        let shaped = shape_spaced(
            text,
            font,
            size,
            " ",
            spacing,
            false,
            features,
            EmojiVariant::Normal,
        );
        let glyph = shaped.glyphs.first().copied().unwrap_or(ShapedGlyph {
            font,
            glyph_id: 0,
            cluster: 0,
            x_advance: 0.0,
            x_offset: 0.0,
            y_offset: 0.0,
        });
        TabContext {
            space: non_negative(shaped.width),
            glyph,
        }
    }

    /// The width of a tab at distance `x` from the content edge: up to the next multiple of the
    /// tab stop distance (CSS Text 3 §4.2), a whole stop when `x` is on one, and 0 when `tab-size`
    /// is 0.
    pub(crate) fn advance(&self, tab: TabSize, x: f32) -> f32 {
        let stop = match tab {
            TabSize::Count(n) => finite(n) * self.space,
            TabSize::Length(l) => finite(l),
        };
        let stop = if stop.is_finite() {
            stop.clamp(0.0, MAX_TAB_STOP)
        } else {
            0.0
        };
        if stop <= 0.0 {
            return 0.0;
        }
        non_negative((stop - finite(x).rem_euclid(stop)).clamp(0.0, stop))
    }

    /// The glyph for a tab `width` px wide: the space glyph with the tab's advance.
    pub(crate) fn glyph(&self, width: f32) -> ShapedGlyph {
        ShapedGlyph {
            cluster: 0,
            x_advance: width,
            x_offset: 0.0,
            y_offset: 0.0,
            ..self.glyph
        }
    }
}

/// The [`ShapeKey`] of text shaped with these inputs.
fn shape_key(
    cache: &LayoutCache,
    (font, size): (FontId, f32),
    spacing: (f32, f32),
    rtl: bool,
    features: &[FontFeatureSetting],
    emoji: EmojiVariant,
) -> ShapeKey {
    ShapeKey {
        font,
        size_bits: size.to_bits(),
        letter_spacing_bits: spacing.0.to_bits(),
        word_spacing_bits: spacing.1.to_bits(),
        rtl,
        features: cache.features_key(features),
        emoji: emoji_code(emoji),
    }
}

/// Outline extraction (including synthetic bold) can dominate long, underlined runs.
/// Keep only what of a glyph crosses a line, relative to its pen, never outlines or the position
/// of a particular glyph.
/// The text system and its font ids are fixed for the lifetime of this inline layout.
pub(crate) struct InkCache<'a, T> {
    text: &'a T,
    crossings: HashMap<Crossing, Option<(f32, f32)>>,
}

/// A face, glyph and size, and the top and bottom of a band below the baseline (as bits).
type Crossing = (FontId, u16, u32, (u32, u32));

impl<'a, T: TextSystem> InkCache<'a, T> {
    pub(crate) fn new(text: &'a T) -> Self {
        Self {
            text,
            crossings: HashMap::new(),
        }
    }

    /// See [`TextSystem::glyph_ink`].
    fn get(
        &mut self,
        font: FontId,
        glyph: u16,
        size: f32,
        (top, bottom): (f32, f32),
    ) -> Option<(f32, f32)> {
        let band = (top.to_bits(), bottom.to_bits());
        let key = (font, glyph, size.to_bits(), band);
        if let Some(&ink) = self.crossings.get(&key) {
            return ink;
        }
        let ink = self.text.glyph_ink(font, glyph, size, (top, bottom));
        if self.crossings.len() < MAX_INK_ENTRIES {
            self.crossings.insert(key, ink);
        }
        ink
    }
}

#[test]
fn ink_cache_keys_by_face_glyph_exact_size_and_band_and_stops_growing() {
    let fonts = lode_text::FontContext::with_bundled_fonts();
    let mut cache = InkCache::new(&fonts);
    let band = (-4.0, -3.0);
    for (font, glyph, size, band) in [
        (FontId(0), 36, 16.0, band),
        (FontId(1), 36, 16.0, band),
        (FontId(0), 37, 16.0, band),
        (FontId(0), 36, 16.25, band),
        (FontId(0), 36, 16.0, (-4.0, -2.0)),
        (FontId(0), 3, 16.0, band), // space: cache the absence of ink too
    ] {
        let expected = fonts.glyph_ink(font, glyph, size, band);
        assert_eq!(expected.is_some(), glyph != 3);
        assert_eq!(cache.get(font, glyph, size, band), expected);
        assert_eq!(cache.get(font, glyph, size, band), expected);
    }
    assert_eq!(cache.crossings.len(), 6);
    for id in 0..MAX_INK_ENTRIES as u16 {
        cache.get(FontId(0), id, 11.0, band);
    }
    let uncached = fonts.glyph_ink(FontId(1), 36, 23.0, band);
    assert!(uncached.is_some());
    assert_eq!(cache.get(FontId(1), 36, 23.0, band), uncached);
    assert_eq!(cache.crossings.len(), MAX_INK_ENTRIES);
}

/// Pushes the decoration `line` of a fragment, cut into segments between the ink of
/// `glyphs` that crosses it when `skip_ink` asks for it (see [`ink_segments`]; otherwise
/// one segment as wide as the fragment).
fn push_decoration<T: TextSystem>(
    out: &mut Vec<DecorationLine>,
    skip_ink: TextDecorationSkipInk,
    line: DecorationLine,
    ink: &mut InkCache<'_, T>,
    baseline: f32,
    glyphs: &[ShapedGlyph],
    ink_size: f32,
) {
    let skips = match skip_ink {
        TextDecorationSkipInk::None => false,
        TextDecorationSkipInk::All => true,
        TextDecorationSkipInk::Auto => line.kind != DecorationKind::LineThrough,
    };
    if !skips || glyphs.is_empty() {
        out.push(line);
        return;
    }
    for (x, width) in ink_segments(ink, &line, baseline, glyphs, ink_size) {
        out.push(DecorationLine { x, width, ..line });
    }
}

/// The segments `(x, width)` of `line`, a decoration line of a fragment `line.width` wide and
/// `line.y` and `line.thickness` in the frame of the content box, left between the ink of
/// `glyphs` (shaped at `ink_size`, their pen starting at `baseline`). A glyph whose ink
/// crosses the line cuts a gap from the first to the last crossing and as far again on both
/// sides as the line is thick; gaps that touch merge, and slivers and empty segments are dropped
/// (a line entirely under crossing ink has no segment).
fn ink_segments<T: TextSystem>(
    cache: &mut InkCache<'_, T>,
    line: &DecorationLine,
    baseline: f32,
    glyphs: &[ShapedGlyph],
    ink_size: f32,
) -> Vec<(f32, f32)> {
    let width = line.width;
    let margin = line.thickness.min(MAX_INK_MARGIN);
    let mut gaps: Vec<(f32, f32)> = Vec::new();
    let mut pen = 0.0;
    for g in glyphs.iter().take(MAX_INK_GLYPHS) {
        let start = pen + g.x_offset;
        pen += g.x_advance;
        if gaps.len() >= MAX_INK_GAPS {
            break;
        }
        // Zero-width glyphs (combining marks, the space) never cut a line on their own.
        if g.x_advance.is_nan() || g.x_advance <= 0.0 {
            continue;
        }
        // The line as seen from the glyph, which sits `y_offset` above the baseline.
        let top = line.y - baseline + g.y_offset;
        let band = (top, top + line.thickness);
        let Some((left, right)) = cache.get(g.font, g.glyph_id, ink_size, band) else {
            continue;
        };
        let (x0, x1) = (
            finite(start + left - margin),
            finite(start + right + margin),
        );
        let (x0, x1) = (x0.max(0.0), x1.min(width));
        if x1 <= x0 {
            continue;
        }
        match gaps.last_mut() {
            Some(last) if x0 <= last.1 => last.1 = last.1.max(x1),
            _ => gaps.push((x0, x1)),
        }
    }
    let mut out = Vec::new();
    let mut x = 0.0;
    for (a, b) in gaps {
        if a > x + MAX_INK_SLIVER {
            out.push((x, a - x));
        }
        x = b;
    }
    if width > x + MAX_INK_SLIVER {
        out.push((x, width - x));
    }
    out
}

/// The width of `body` shaped left to right on its own ([`shape_spaced`]), through the page's
/// [`LayoutCache`] when there is one: the same entries as [`InlineContext::shape_cached`], whose
/// stored width is that of the same shaping.
fn shaped_width<T: TextSystem>(
    cache: Option<&LayoutCache>,
    text: &T,
    (font, size): (FontId, f32),
    body: &str,
    spacing: (f32, f32),
    features: &[FontFeatureSetting],
    emoji: EmojiVariant,
) -> f32 {
    let Some(cache) = cache else {
        return shape_spaced(text, font, size, body, spacing, false, features, emoji).width;
    };
    let key = cache.hash_key(
        shape_key(cache, (font, size), spacing, false, features, emoji),
        body,
    );
    if let Some(width) = cache.width_hashed(&key, body) {
        return width;
    }
    let shaped = shape_spaced(text, font, size, body, spacing, false, features, emoji);
    cache.put_hashed(key, body, &shaped);
    shaped.width
}

/// The width of `s` laid out from distance `x` from the content edge, tabs included. Its
/// pieces are shaped through `cache` when there is one (see [`shaped_width`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn tabbed_width<T: TextSystem>(
    text: &T,
    cache: Option<&LayoutCache>,
    (font, size): (FontId, f32),
    spacing: (f32, f32),
    tab: TabSize,
    s: &str,
    x: f32,
    features: &[FontFeatureSetting],
    emoji: EmojiVariant,
) -> f32 {
    if !s.contains('\t') {
        return non_negative(shaped_width(
            cache,
            text,
            (font, size),
            s,
            spacing,
            features,
            emoji,
        ));
    }
    let ctx = TabContext::new(text, font, size, spacing, features);
    let mut at = x;
    for chunk in s.split_inclusive('\t') {
        let body = chunk.strip_suffix('\t');
        let plain = body.unwrap_or(chunk);
        if !plain.is_empty() {
            at = finite(
                at + non_negative(shaped_width(
                    cache,
                    text,
                    (font, size),
                    plain,
                    spacing,
                    features,
                    emoji,
                )),
            );
        }
        if body.is_some() {
            at = finite(at + ctx.advance(tab, at));
        }
    }
    non_negative(at - x)
}

/// What [`cluster_widths`] needs to know about an inline item: font, size, (letter, word) spacing,
/// for an atomic inline its advance, and the OpenType features.
pub(crate) type RunInfo = (
    FontId,
    f32,
    (f32, f32),
    Option<f32>,
    Vec<FontFeatureSetting>,
    EmojiVariant,
);

/// The grapheme clusters of `range` of the paragraph as (start offset, width px), in text order:
/// the shaper's clusters per run, one cluster per atomic inline. A run boundary is a cluster
/// boundary. Cost is linear in the length of the range.
pub(crate) fn cluster_widths<T: TextSystem>(
    text: &T,
    p: &Paragraph,
    range: Range<usize>,
    mut info: impl FnMut(usize) -> RunInfo,
) -> Vec<(usize, f32)> {
    let mut out: Vec<(usize, f32)> = Vec::new();
    let first = p.runs.partition_point(|r| r.range.end <= range.start);
    for run in p.runs[first..]
        .iter()
        .take_while(|r| r.range.start < range.end)
    {
        let lo = range.start.max(run.range.start);
        let hi = range.end.min(run.range.end);
        let Some(slice) = p.text.get(lo..hi).filter(|s| !s.is_empty()) else {
            continue;
        };
        let (font, mut size, spacing, atomic, features, emoji) = info(run.item);
        if run.small {
            size *= SMALL_CAPS_SCALE;
        }
        if run.atomic {
            out.push((lo, non_negative(atomic.unwrap_or(0.0))));
            continue;
        }
        let shaped = shape_spaced(text, font, size, slice, spacing, false, &features, emoji);
        let mut run_clusters: Vec<(usize, f32)> = Vec::new();
        for g in &shaped.glyphs {
            let at = lo.saturating_add(usize::try_from(g.cluster).unwrap_or(usize::MAX));
            if !p.text.is_char_boundary(at) || at >= hi {
                continue;
            }
            match run_clusters.last_mut() {
                Some(c) if c.0 == at => c.1 += g.x_advance,
                _ => run_clusters.push((at, g.x_advance)),
            }
        }
        // Right-to-left shaping lists clusters in descending order.
        run_clusters.sort_by_key(|c| c.0);
        run_clusters.dedup_by(|later, kept| {
            let same = later.0 == kept.0;
            if same {
                kept.1 += later.1;
            }
            same
        });
        if run_clusters.first().is_none_or(|c| c.0 != lo) {
            // The shaper reported nothing at the start (no glyphs): one zero-width cluster.
            run_clusters.insert(0, (lo, 0.0));
        }
        out.extend(run_clusters.into_iter().map(|(o, w)| (o, non_negative(w))));
    }
    out
}

/// Whether `overflow-wrap` lets a line break at byte `offset` (strictly inside the paragraph)
/// when a word does not fit: wrapping is on and the run before or after (the one that decides
/// when both belong to one item) has `break-word` or `anywhere`.
fn emergency_allowed(p: &Paragraph, offset: usize) -> bool {
    if offset == 0 || offset >= p.text.len() {
        return false;
    }
    let breaks = |r: &crate::whitespace::Run| r.wrap && r.overflow_wrap != OverflowWrap::Normal;
    match (p.run_at(offset - 1), p.run_at(offset)) {
        (Some(a), Some(b)) if a.item == b.item => breaks(a),
        (Some(a), Some(b)) => breaks(a) || breaks(b),
        _ => false,
    }
}

/// Whether `c` hangs at the start of the first line under `hanging-punctuation: first`: an
/// opening bracket (Ps), an initial quote (Pi) or an ASCII quote (CSS Text 3 §8.2.1). The
/// general categories are listed for the common scripts, not looked up in full.
fn is_opening_punctuation(c: char) -> bool {
    matches!(
        c,
        '(' | '['
            | '{'
            | '"'
            | '\''
            | '\u{AB}'
            | '\u{2018}'
            | '\u{201B}'
            | '\u{201C}'
            | '\u{201F}'
            | '\u{2039}'
            | '\u{201A}'
            | '\u{201E}'
            | '\u{2329}'
            | '\u{3008}'
            | '\u{300A}'
            | '\u{300C}'
            | '\u{300E}'
            | '\u{3010}'
            | '\u{3014}'
            | '\u{3016}'
            | '\u{3018}'
            | '\u{301A}'
            | '\u{301D}'
            | '\u{FF08}'
            | '\u{FF3B}'
            | '\u{FF5B}'
            | '\u{FF5F}'
            | '\u{FF62}'
    )
}

/// Whether `c` hangs at the end of the last line under `hanging-punctuation: last`: a closing
/// bracket (Pe), a final quote (Pf) or an ASCII quote.
fn is_closing_punctuation(c: char) -> bool {
    matches!(
        c,
        ')' | ']'
            | '}'
            | '"'
            | '\''
            | '\u{BB}'
            | '\u{2019}'
            | '\u{201D}'
            | '\u{203A}'
            | '\u{232A}'
            | '\u{3009}'
            | '\u{300B}'
            | '\u{300D}'
            | '\u{300F}'
            | '\u{3011}'
            | '\u{3015}'
            | '\u{3017}'
            | '\u{3019}'
            | '\u{301B}'
            | '\u{301E}'
            | '\u{301F}'
            | '\u{FF09}'
            | '\u{FF3D}'
            | '\u{FF5D}'
            | '\u{FF60}'
            | '\u{FF63}'
    )
}

/// Whether `c` is a stop or comma that `force-end` / `allow-end` hang (CSS Text 3 §8.2.1).
fn is_stop_or_comma(c: char) -> bool {
    matches!(
        c,
        ',' | '.'
            | '\u{60C}'
            | '\u{6D4}'
            | '\u{3001}'
            | '\u{3002}'
            | '\u{FE50}'
            | '\u{FE51}'
            | '\u{FE52}'
            | '\u{FE61}'
            | '\u{FE63}'
            | '\u{FF0C}'
            | '\u{FF0E}'
            | '\u{FF61}'
            | '\u{FF64}'
    )
}

/// The advance of the glyphs of the one character of piece `p` that starts at byte `at` of its
/// text and is `len` bytes long, if that character has glyphs of its own (a cluster boundary
/// on both sides) and they all have a glyph.
fn char_advance(p: &Piece, at: usize, len: usize) -> Option<f32> {
    let (lo, hi) = (u32::try_from(at).ok()?, u32::try_from(at + len).ok()?);
    let mut width = 0.0f32;
    let mut any = false;
    for g in p.glyphs.iter() {
        if g.cluster >= lo && g.cluster < hi {
            width += g.x_advance;
            any = true;
        }
    }
    (any && width.is_finite() && width > 0.0).then_some(width)
}

/// Logical start and end discounts. A character at the paragraph level stays on the
/// visual edge under bidi reordering. Interior isolates and inline borders block hanging.
fn hanging_widths(
    hp: lode_css::HangingPunctuation,
    para: &str,
    pieces: &[Piece],
    first_line: bool,
    last_line: bool,
    overflows: bool,
    base: u8,
) -> (f32, f32) {
    use lode_css::HangingEnd;
    if !hp.first && !hp.last && hp.end == HangingEnd::None {
        return (0.0, 0.0);
    }
    let mut start = 0.0;
    if hp.first && first_line {
        let lead = pieces
            .iter()
            .find(|p| p.edge == Edge::None || p.width != 0.0);
        if let Some(p) = lead
            && p.edge == Edge::None
            && !p.hang
            && p.level == base
            && let Some(c) = p.text.get(para).chars().next()
            && is_opening_punctuation(c)
        {
            start = char_advance(p, 0, c.len_utf8()).unwrap_or(0.0);
        }
    }
    let mut end = 0.0;
    if (hp.last && last_line) || hp.end != HangingEnd::None {
        let tail = pieces
            .iter()
            .rev()
            .find(|p| !p.hang && (p.edge == Edge::None || p.width != 0.0));
        if let Some(p) = tail
            && p.edge == Edge::None
            && !p.hang
            && p.level == base
            && let text = p.text.get(para)
            && let Some(c) = text.chars().next_back()
        {
            let at = text.len() - c.len_utf8();
            let hangs = if is_stop_or_comma(c) {
                match hp.end {
                    HangingEnd::Force => true,
                    HangingEnd::Allow => overflows,
                    HangingEnd::None => false,
                }
            } else {
                hp.last && last_line && is_closing_punctuation(c)
            };
            // The same character cannot hang at both ends of a line.
            let lone =
                start > 0.0 && at == 0 && pieces.iter().filter(|q| q.width != 0.0).count() == 1;
            if hangs && !lone {
                end = char_advance(p, at, c.len_utf8()).unwrap_or(0.0);
            }
        }
    }
    (finite(start), finite(end))
}

/// Distributes the free space of a line `avail` px wide equally over its justification
/// opportunities by widening the glyph advance of each slot (the last glyph of the cluster).
/// Does nothing when the line overflows, is full, has no opportunity or `text-justify: none`,
/// and skips hanging spaces. `auto` chooses inter-character spacing for unspaced CJK
/// lines and inter-word spacing elsewhere. `inter-word` uses word separators.
/// `inter-character` uses the gaps between grapheme clusters (the shaper's clusters, so not
/// inside a cluster or ligature) and between inline text pieces.
fn justify(pieces: &mut [Piece], para: &str, avail: f32, mode: TextJustify, line_bidi: bool) {
    if mode == TextJustify::None {
        return;
    }
    let used: f32 = pieces.iter().filter(|p| !p.hung).map(|p| p.width).sum();
    let free = finite(avail - used);
    if free <= FIT_EPSILON {
        return;
    }
    // The visual (left to right) order of the pieces. A line with more runs than bidi reorders
    // stays in logical order, as in `finish_line`.
    let order: Option<Vec<usize>> =
        (line_bidi && pieces.len() <= MAX_BIDI_RUNS_PER_LINE).then(|| {
            let levels: Vec<u8> = pieces.iter().map(|p| p.level).collect();
            bidi::visual_order(&levels)
        });
    let order = order.as_deref();
    // On lines without word spaces use the existing cluster-aware path
    // for CJK. Never fall back to letter spacing on a single Latin word.
    let between_clusters = mode == TextJustify::InterCharacter
        || (mode == TextJustify::Auto
            && !pieces.iter().any(|p| p.text.get(para).contains(' '))
            && pieces
                .iter()
                .any(|p| p.text.get(para).chars().any(is_autospace_ideograph)));
    let count = if between_clusters {
        count_inter_character(pieces, para, order)
    } else {
        let mut count = 0usize;
        for p in pieces.iter() {
            let bytes = p.text.get(para).as_bytes();
            if !may_justify(p, bytes) {
                continue;
            }
            count += (0..p.glyphs.len())
                .filter(|&i| justify_slot(p, bytes, i))
                .count();
        }
        count
    };
    if count == 0 {
        return;
    }
    let extra = finite(free / count as f32);
    if between_clusters {
        apply_inter_character(pieces, para, order, extra);
        return;
    }
    for p in pieces.iter_mut() {
        let bytes = p.text.get(para).as_bytes();
        let mut slots = 0usize;
        if may_justify(p, bytes) {
            for i in 0..p.glyphs.len() {
                if justify_slot(p, bytes, i) {
                    let g = &mut p.glyphs[i];
                    g.x_advance = finite(g.x_advance + extra);
                    slots += 1;
                }
            }
        }
        p.width = finite(p.width + extra * slots as f32);
    }
}

/// Whether piece `p`, holding text of paragraph `para`, is a run of grapheme clusters for
/// `text-justify: inter-character`: it does not hang, has no inline box edge, and has text
/// and glyphs (an atomic inline or a box edge is not a cluster).
fn is_cluster_piece(p: &Piece, para: &str) -> bool {
    !p.hung && p.edge == Edge::None && !p.glyphs.is_empty() && !p.text.get(para).is_empty()
}

/// The cluster boundaries inside piece `p` for `text-justify: inter-character`: every glyph
/// whose next glyph starts another shaper cluster (the last glyph of a cluster).
fn inter_character_slots(p: &Piece) -> usize {
    (0..p.glyphs.len().saturating_sub(1))
        .filter(|&i| p.glyphs[i + 1].cluster != p.glyphs[i].cluster)
        .count()
}

/// The justification opportunities of `text-justify: inter-character` on the line: the gaps
/// between the clusters of each piece, plus one between consecutive pieces of the same run
/// (edge pieces are transparent; a hung piece, an atomic inline or a piece without glyphs
/// separates runs). `order` is the visual order of the pieces when it differs from logical order.
fn count_inter_character(pieces: &[Piece], para: &str, order: Option<&[usize]>) -> usize {
    let mut count = 0usize;
    let mut prev: Option<usize> = None;
    for k in 0..pieces.len() {
        let i = order.map_or(k, |o| o[k]);
        let p = &pieces[i];
        if is_cluster_piece(p, para) {
            if prev.is_some() {
                count += 1;
            }
            count += inter_character_slots(p);
            prev = Some(i);
        } else if p.edge == Edge::None {
            prev = None;
        }
    }
    count
}

/// Adds `extra` px to every opportunity of [`count_inter_character`] on the line.
fn apply_inter_character(pieces: &mut [Piece], para: &str, order: Option<&[usize]>, extra: f32) {
    let mut prev: Option<usize> = None;
    for k in 0..pieces.len() {
        let i = order.map_or(k, |o| o[k]);
        if is_cluster_piece(&pieces[i], para) {
            if let Some(prev_idx) = prev {
                let p = &mut pieces[prev_idx];
                if let Some(g) = p.glyphs.last_mut() {
                    g.x_advance = finite(g.x_advance + extra);
                    p.width = finite(p.width + extra);
                }
            }
            let p = &mut pieces[i];
            let mut slots = 0usize;
            let last = p.glyphs.len().saturating_sub(1);
            for gi in 0..last {
                if p.glyphs[gi + 1].cluster != p.glyphs[gi].cluster {
                    let g = &mut p.glyphs[gi];
                    g.x_advance = finite(g.x_advance + extra);
                    slots += 1;
                }
            }
            p.width = finite(p.width + extra * slots as f32);
            prev = Some(i);
        } else if pieces[i].edge == Edge::None {
            prev = None;
        }
    }
}

/// Whether piece `p` with text `text` can have a [`justify_slot`] at all: it does not hang and
/// its text holds the first byte of U+0020 or U+00A0.
fn may_justify(p: &Piece, text: &[u8]) -> bool {
    !p.hung && text.iter().any(|&b| b == b' ' || b == 0xC2)
}

/// Whether glyph `i` of `p` takes the extra space of a separator cluster in [`justify`]: it is
/// the last glyph of a cluster that starts with a word separator, in a piece that does not hang
/// (CSS Text 3 §6.4.1; of the word-separator characters only U+0020 and U+00A0 are handled).
/// `text` is the piece's text. Only the cluster's first byte(s) are looked at: U+0020 is the
/// byte 0x20 and U+00A0 the bytes 0xC2 0xA0, and neither byte starts a character otherwise (an
/// offset inside a character, or past the text, is no separator).
fn justify_slot(p: &Piece, text: &[u8], i: usize) -> bool {
    if p.hung {
        return false;
    }
    let Some(g) = p.glyphs.get(i) else {
        return false;
    };
    if p.glyphs.get(i + 1).is_some_and(|n| n.cluster == g.cluster) {
        return false;
    }
    let Ok(c) = usize::try_from(g.cluster) else {
        return false;
    };
    text.get(c) == Some(&b' ') || text.get(c..c.saturating_add(2)) == Some(&[0xC2, 0xA0][..])
}

/// The hyphen of a soft hyphen break: U+2010 if the font has a glyph for it, else U+002D.
pub(crate) fn hyphen_run<T: TextSystem>(
    text: &T,
    font: FontId,
    size_px: f32,
    spacing: (f32, f32),
    features: &[FontFeatureSetting],
) -> (&'static str, lode_text::ShapedRun) {
    let first = shape_spaced(
        text,
        font,
        size_px,
        "\u{2010}",
        spacing,
        false,
        features,
        EmojiVariant::Normal,
    );
    if !first.glyphs.is_empty() && first.glyphs.iter().all(|g| g.glyph_id != 0) {
        return ("\u{2010}", first);
    }
    (
        "-",
        shape_spaced(
            text,
            font,
            size_px,
            "-",
            spacing,
            false,
            features,
            EmojiVariant::Normal,
        ),
    )
}

/// Puts the hyphen `h` after the last content of `line`, before trailing element edges.
fn insert_hyphen(line: &mut Vec<Piece>, h: Piece) {
    let at = line
        .iter()
        .rposition(|p| p.edge == Edge::None)
        .map_or(line.len(), |k| k + 1);
    line.insert(at, h);
}

/// CSS Text 3, Japanese non-starters. Never manufacture a boundary
/// inside a cluster. The caller supplies grapheme boundaries for additions.
fn kana_nonstarter(c: char) -> bool {
    "ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶーｧｨｩｪｫｯｬｭｮｰ".contains(c)
        || ('ㇰ'..='ㇿ').contains(&c)
}

fn tailored_cut(p: &Paragraph, o: usize) -> Option<bool> {
    let mode = p.run_at(o)?.line_break;
    if !matches!(
        mode,
        LineBreak::Loose | LineBreak::Normal | LineBreak::Strict
    ) {
        return None;
    }
    let after = p.text[o..].chars().next()?;
    let before = p.text[..o].chars().next_back()?;
    if !is_autospace_ideograph(before) {
        return None;
    }
    if kana_nonstarter(after) {
        return Some(mode != LineBreak::Strict);
    }
    if "々〻ゝゞヽヾ・：；！？".contains(after) && mode == LineBreak::Loose {
        return Some(true);
    }
    None
}

/// The cuts of a paragraph: allowed break offsets in increasing order (`true`
/// marks a mandatory break), ending with the paragraph end.
pub(crate) fn break_cuts<T: TextSystem>(text: &T, p: &Paragraph) -> Vec<(usize, bool)> {
    let _t = crate::timing::scope(crate::timing::Stage::LineBreaking);
    let len = p.text.len();
    let opportunities = text.break_opportunities(&p.text);
    // One cut per opportunity at most, and the paragraph end.
    let mut cuts: Vec<(usize, bool)> = Vec::with_capacity(opportunities.len() + 1);
    let mut runs = RunCursor::new(&p.runs);
    for bo in opportunities {
        let o = bo.offset;
        if o == 0 || o >= len || !p.text.is_char_boundary(o) {
            continue;
        }
        if !bo.mandatory {
            let around = (runs.at(o - 1), runs.at(o));
            if !wrap_between(p, o, around)
                || kept_between(p, o, around)
                || tailored_cut(p, o) == Some(false)
            {
                continue;
            }
        }
        cuts.push((o, bo.mandatory));
    }
    // Soft hyphens (`hyphens: manual`).
    for &o in &p.shy {
        if o > 0 && o < len && p.is_shy_cut(o) && wrap_allowed(p, o) {
            cuts.push((o, false));
        }
    }
    // `word-break: break-all`: letters and digits break like ideographs.
    if p.runs
        .iter()
        .any(|r| r.wrap && r.word_break == WordBreak::BreakAll)
    {
        for bo in text.break_opportunities_break_all(&p.text) {
            let o = bo.offset;
            if o > 0
                && o < len
                && p.text.is_char_boundary(o)
                && !bo.mandatory
                && break_all_at(p, o)
                && wrap_allowed(p, o)
            {
                cuts.push((o, false));
            }
        }
    }
    if p.runs.iter().any(|r| {
        r.wrap
            && matches!(
                r.line_break,
                LineBreak::Anywhere | LineBreak::Normal | LineBreak::Loose
            )
    }) {
        for o in text.grapheme_boundaries(&p.text) {
            if o > 0
                && o < len
                && p.text.is_char_boundary(o)
                && wrap_allowed(p, o)
                && (line_break_anywhere_at(p, o)
                    || (tailored_cut(p, o) == Some(true)
                        && !kept_between(p, o, (p.run_at(o - 1), p.run_at(o)))))
            {
                cuts.push((o, false));
            }
        }
    }
    // CSS Text 3 §5.1: soft wrap opportunities before and after each atomic
    // inline. Not before a space that follows it: the opportunity after that
    // space serves, and a line never starts with a collapsible space.
    let bytes = p.text.as_bytes();
    // Not next to no-break glue other than U+00A0 (U+0F12, U+202F, ...), a word joiner or a
    // zero-width joiner.
    for r in p.runs.iter().filter(|r| r.atomic) {
        for (o, before) in [(r.range.start, true), (r.range.end, false)] {
            if o > 0 && o < len && bytes.get(o) != Some(&b' ') && wrap_allowed(p, o) {
                let (prev, next) = (p.text[..o].chars().next_back(), p.text[o..].chars().next());
                let forbidden = if before {
                    lode_text::object_break_forbidden(prev, None)
                } else {
                    lode_text::object_break_forbidden(None, next)
                };
                if !forbidden {
                    cuts.push((o, false));
                }
            }
        }
    }
    // `break-spaces`: a soft wrap opportunity after every preserved space.
    for r in p.runs.iter().filter(|r| r.break_spaces) {
        for o in r.range.clone() {
            if bytes.get(o) == Some(&b' ') && o + 1 < len && wrap_allowed(p, o + 1) {
                cuts.push((o + 1, false));
            }
        }
    }
    cuts.sort_by_key(|c| c.0);
    cuts.dedup_by(|later, kept| {
        let same = later.0 == kept.0;
        if same {
            kept.1 |= later.1;
        }
        same
    });
    cuts.push((len, false));
    cuts
}

/// Whether `word-break: break-all` applies at `offset`: the run before or after (the one that
/// decides when both belong to one item) has it.
fn break_all_at(p: &Paragraph, offset: usize) -> bool {
    let all = |r: &crate::whitespace::Run| r.word_break == WordBreak::BreakAll;
    match (p.run_at(offset - 1), p.run_at(offset)) {
        (Some(a), Some(b)) if a.item == b.item => all(a),
        (Some(a), Some(b)) => all(a) || all(b),
        _ => false,
    }
}

/// Whether `line-break: anywhere` applies at `offset`: the run before or after (the one that
/// decides when both belong to one item) has it.
fn line_break_anywhere_at(p: &Paragraph, offset: usize) -> bool {
    let any = |r: &crate::whitespace::Run| r.line_break == LineBreak::Anywhere;
    match (p.run_at(offset - 1), p.run_at(offset)) {
        (Some(a), Some(b)) if a.item == b.item => any(a),
        (Some(a), Some(b)) => any(a) || any(b),
        _ => false,
    }
}

/// `word-break: keep-all`: no soft wrap opportunity between two letters or digits (which in this
/// line breaker only exist between ideographs, kana and Hangul) when both sides are `keep-all`.
/// `around` holds the runs at `offset - 1` and `offset`.
fn kept_between(p: &Paragraph, offset: usize, around: (Option<&Run>, Option<&Run>)) -> bool {
    let keep = |r: &Run| r.word_break == WordBreak::KeepAll;
    let (Some(a), Some(b)) = around else {
        return false;
    };
    if !(keep(a) && keep(b)) {
        return false;
    }
    let before = p.text[..offset].chars().next_back();
    let after = p.text[offset..].chars().next();
    before.is_some_and(char::is_alphanumeric) && after.is_some_and(char::is_alphanumeric)
}

/// Whether a soft wrap at byte `offset` (strictly inside the paragraph) is allowed.
fn wrap_allowed(p: &Paragraph, offset: usize) -> bool {
    wrap_between(p, offset, (p.run_at(offset - 1), p.run_at(offset)))
}

/// [`wrap_allowed`] with `around`, the runs at `offset - 1` and `offset`.
///
/// Between two elements either side is enough, but the space that would hang at the end of the line
/// alone decides about the break after it (CSS Text 3 §5.1), with those collapsed into it.
fn wrap_between(p: &Paragraph, offset: usize, around: (Option<&Run>, Option<&Run>)) -> bool {
    match around {
        (Some(a), Some(b))
            if a.item == b.item || p.text.as_bytes().get(offset - 1) == Some(&b' ') =>
        {
            a.wrap || p.space_wraps.binary_search(&offset).is_ok()
        }
        (Some(a), Some(b)) => a.wrap || b.wrap,
        _ => true,
    }
}

/// [`Paragraph::run_at`] for a sequence of offsets that mostly increase (the break opportunities
/// of a paragraph): the runs are walked forward from the last answer, and searched again when an
/// offset goes back. Answers are those of `run_at`.
struct RunCursor<'p> {
    runs: &'p [Run],
    /// The number of runs that end at or before `last`.
    i: usize,
    last: usize,
}

impl<'p> RunCursor<'p> {
    fn new(runs: &'p [Run]) -> Self {
        RunCursor {
            runs,
            i: runs.partition_point(|r| r.range.end == 0),
            last: 0,
        }
    }

    fn at(&mut self, offset: usize) -> Option<&'p Run> {
        if offset < self.last {
            self.i = self.runs.partition_point(|r| r.range.end <= offset);
        } else {
            while self.runs.get(self.i).is_some_and(|r| r.range.end <= offset) {
                self.i += 1;
            }
        }
        self.last = offset;
        self.runs.get(self.i).filter(|r| r.range.contains(&offset))
    }
}

/// `text-combine-upright: all` across inline element boundaries (CSS Writing Modes 4 §9.1):
/// the combined pieces of a line that touch (only inline element edges without width, border,
/// padding, margin or `vertical-align` between them) share one one-em cell. The cell is scaled
/// by the natural width of all of them together; the last piece carries the em of advance and
/// the others none, so every piece is drawn from the start of the cell at its own offset.
/// Deviations: a cell is only formed from pieces of the same line, of the same bidi level and
/// font size and of at most [`MAX_COMBINED_UPRIGHT_BYTES`] bytes together (otherwise they stay
/// separate cells), and a line break between the pieces splits it into one cell per line.
fn combine_across_elements(pieces: &mut [Piece], para: &str, all: impl Fn(usize) -> bool) {
    let mut i = 0;
    while i < pieces.len() {
        if pieces[i].combine.is_none() {
            i += 1;
            continue;
        }
        // The cell: pieces `i..end`, with edges without effect between them.
        let (level, em) = (pieces[i].level, pieces[i].width);
        let mut members = vec![i];
        let mut k = i + 1;
        while let Some(p) = pieces.get(k) {
            let transparent = p.edge != Edge::None && p.width == 0.0 && !p.keep;
            if p.combine.is_some() {
                if p.level != level || (p.width - em).abs() > 1e-3 {
                    break;
                }
                members.push(k);
            } else if !transparent {
                break;
            }
            k += 1;
        }
        let end = members.last().map_or(i + 1, |l| l + 1);
        let bytes: usize = members
            .iter()
            .map(|&m| pieces[m].text.get(para).len())
            .sum();
        if members.len() < 2
            || bytes > MAX_COMBINED_UPRIGHT_BYTES
            || !members.iter().all(|&m| all(pieces[m].item))
        {
            i = end;
            continue;
        }
        let total: f32 = members
            .iter()
            .map(|&m| pieces[m].glyphs.iter().map(|g| g.x_advance).sum::<f32>())
            .sum();
        let scale = if total > em && total > 0.0 {
            em / total
        } else {
            1.0
        };
        let mut before = 0.0;
        let last = members.len() - 1;
        for (n, &m) in members.iter().enumerate() {
            let own: f32 = pieces[m].glyphs.iter().map(|g| g.x_advance).sum();
            pieces[m].combine = Some(Combine {
                scale,
                before: finite(before),
                total: finite(total),
            });
            pieces[m].width = if n == last { em } else { 0.0 };
            before += own;
        }
        i = end;
    }
}
