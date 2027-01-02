//! Lodestone layout: box generation, block layout, inline text.
//!
//! CONTRACT (shared with lode-paint and lodestone): the public types in this file
//! and the signature of `layout` must not change without the architect's agreement.
//!
//! Pipeline: [`box_gen`] builds block boxes with inline item lists from the
//! styled DOM, [`whitespace`] processes white space per inline formatting
//! context, [`inline`] breaks text into line boxes and [`block`] lays out blocks
//! in normal flow with margin collapsing. `display: inline-block` boxes are
//! atomic inline items, and `display: flex | inline-flex` containers are laid out by [`flex`]
//! (CSS Flexbox 1 §9, with `flex-wrap`, `order` and `gap`) `display: grid | inline-grid` boxes by [`grid`] (CSS Grid 1, part 1) and `display: table | inline-table` boxes by
//! [`table`] (CSS 2.1 §17, separated borders, automatic layout; `colspan` / `rowspan` are
//! ignored); [`intrinsic`] computes the min-/max-content widths
//! that shrink-to-fit needs, [`block`] lays out atomic inlines' contents as a block formatting
//! context and [`inline`] places them on lines. Each module documents its
//! rules and simplifications.
//!
//! Conventions: coordinates are px (y down), relative to the content-box origin of the box that
//! holds them, the root's being the document origin (see the `coords` module; the display list
//! and everything the engine reports are in absolute document px);
//! `LengthPercentage*::Percent(p)` is read as `p` percent (`Percent(50.0)` is 50%);
//! `Calc` resolves against the same basis as a percentage would.
//! The root's containing block is the viewport (initial containing block).
//!
//! Positioning: `position: relative` with `top`/`right`/`bottom`/`left` (CSS 2.1 §9.4.3) offsets
//! a box and its whole subtree (line boxes, text, decorations, `inline-block` boxes and list
//! markers) after layout; siblings and the parent's height are computed from the unshifted
//! position. Only block-level boxes are offset (a relatively positioned inline element's text
//! is not; a relatively positioned `inline-block` is not offset either).
//! `position: sticky` (CSS Positioned Layout 3 §3.4) is laid out in flow like `relative` without an
//! offset and is a containing block for absolute descendants; [`apply_sticky`] then moves each
//! one for a scroll offset (see the `sticky` module for the rules and limits). There is no z-index: relatively positioned boxes paint in normal tree order (CSS
//! 2.1 Appendix E would paint them above in-flow non-positioned content).
//!
//! `position: absolute | fixed` (CSS 2.1 §9.6, §10.3.7, §10.6.4): the box leaves normal flow and
//! is laid out, after its containing block's size is known, against the padding box of the
//! nearest block-level ancestor with `position` other than `static` (or the initial containing
//! block: the viewport at the origin). It is appended to that box's `children`, so it paints after
//! the box's in-flow content and is clipped only by that box's `overflow` and its ancestors'
//! (§11.1.1); such a box may therefore have both `lines` and `children`. Deviations: `fixed` is
//! `absolute` against the initial containing block and scrolls with the page; an `inline-block`
//! is a containing block for its out-of-flow descendants; the static position is where a block
//! would start after the preceding in-flow siblings (below the lines for inline content);
//! out-of-flow boxes do not grow `document_height`; at most `block::MAX_ABS_BOXES` per document.
//!
//! Overflow: `overflow-x`/`overflow-y` are carried in the computed style and painted as a clip
//! to the padding box on each clipping axis (see lode-paint); a box with `overflow` other than
//! `visible` or `clip` establishes a block formatting context (its margins do not collapse with
//! its children's, see [`block`]) but is otherwise laid out as before. The root's and (for an
//! HTML root) the `<body>`'s values are reset to `visible` as they belong to the viewport.
//! `scrollbar-gutter: stable` reserves the gutter of a scrollbar (the width of `scrollbar-width`)
//! on the physical right edge, or on both edges for `both-edges`, of a scroll container and of
//! the root's viewport, whether or not the content overflows; the padding box keeps its size,
//! the content width shrinks and the scrollport excludes the gutter. Scrollbars themselves are
//! overlays painted by the embedding engine; `scroll` and `auto` lay out like `hidden` (see
//! [`scroll`]).
//!
//! Replaced elements: `<img>` is a replaced element (see [`replaced`]): atomic inline by default,
//! or a block when `display: block`, sized from the decoded image (passed in as an [`ImageMap`]
//! to [`layout_with_images`]) and the CSS sizing properties; the box carries
//! [`LayoutBox::replaced`] for painting. A `<canvas>` is a replaced box while scripting is
//! enabled, with its natural size from the `width` / `height` attributes (300 x 150 by default)
//! and a transparent image until a drawing context paints it; without scripting its children are
//! laid out as fallback content (HTML §4.12.5). An `<iframe>` is a replaced box with the natural
//! size 300 x 150 px and no natural ratio ([`ControlMark::Frame`]); the embedder paints its nested
//! document. A `<video>` is a replaced box (always, whatever scripting): its natural size is its
//! `width` / `height` attribute pair parsed as non-negative integers (default 300 x 150), an
//! already decoded `poster` image paints in it with `object-fit` (the UA sheet uses `contain`) or
//! it paints transparently, and its `<source>` / `<track>` children and fallback content are not
//! laid out. Media playback, decoding, poster fetches and controls are not supported.
//!
//! Not supported in milestone 1: `clear` and float containment, //! `colspan` / `rowspan` and collapsed borders in tables,
//! `list-style-position: inside`, list images, painting of
//! inline elements' own boxes (background, border, padding, margins of inline
//! elements are ignored; `inline-block` boxes are painted), bidi and vertical inline flow (the vertical block flow is in [`vertical`]). `min-*` / `max-*`
//! sizes and `box-sizing` apply to block and inline-block boxes.

mod aspect;
mod bidi;
mod block;
mod block_cache;
mod box_gen;
mod box_reuse;
mod cache;
mod coords;
mod counters;
mod edits;
mod ellipsis;
mod emphasis;
mod first_letter;
mod first_line;
mod flex;
mod grid;
mod inline;
mod intrinsic;
mod line_clamp;
mod list;
mod marks;
mod mathml;
mod multicol;
mod repaint;
mod replaced;
mod scroll;
mod shape;
pub use shape::flatten_shape;
mod sticky;
mod subtree;
mod table;
mod table_grid;
mod text_system;
mod text_transform;
mod timing;
pub mod transform;
mod unicode_category;
mod vertical;
mod whitespace;
mod zoom;

#[cfg(test)]
mod tests;

use lode_css::{Color, ComputedStyle, Overflow, SharedStyle};
use lode_dom::{NodeId, NodeMap};
use lode_text::{FontId, ShapedGlyph};

pub use box_gen::MAX_DEPTH;
pub use coords::{content_origin, placed, placed_border_box};
pub use edits::{BoxPath, box_paths, copy_boxes};
pub use emphasis::{EmphasisMarks, MAX_EMPHASIS_MARKS};
pub use inline::content_area;
pub use list::{BulletShape, ListMarker, MarkerImage};
pub use mathml::is_space_like;
pub use repaint::{TreeOrder, place_canvases, place_images, repaint_styles};
pub use replaced::{
    ControlMark, FRAME_HEIGHT, FRAME_WIDTH, ImageEntry, ImageMap, MAX_ALT_CHARS, MAX_DENSITY,
    MIN_DENSITY, ReplacedContent,
};
pub use scroll::{
    MIN_OVERFLOW, SCROLLBAR_GUTTER, ScrollContainer, ScrollFrame, THIN_SCROLLBAR_GUTTER,
    apply_scroll, box_frames, container_gutter, container_gutters, is_container, overflow_area,
    scroll_containers, scroll_containers_around, scroll_frames, scroll_range, scrollable_area,
    scrollbar_gutter, scrollbar_gutters, scrolled_direction, viewport_user_scrolls,
};
pub use sticky::{
    MAX_STICKY_DEPTH, ScrollerSticky, StickyShift, StickyStep, apply_sticky, compositor_sticky,
    has_sticky, has_viewport_effects, holds_fixed, scroller_stickies, sideways_sticky,
    skips_auto_contents, sticks_in_overflow, sticky_nodes, stuck_states, viewport_for_compositor,
    viewport_for_compositor_in, viewport_for_paint,
};

use block::{BlockLayout, CollapsedMargin, ContainingBlock, Flow};
pub use cache::{LayoutCache, MAX_CACHE_BYTES};
use text_system::{TextSystem, finite, non_negative};
pub use timing::LayoutTimings;

#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn expanded_by(self, e: EdgeSizes) -> Rect {
        Rect {
            x: self.x - e.left,
            y: self.y - e.top,
            width: self.width + e.left + e.right,
            height: self.height + e.top + e.bottom,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct EdgeSizes {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// The CSS box model of one box. `content.{x, y}` is the offset of the content box from the
/// content-box origin of the parent box (document px for the root); the other boxes derive from
/// it, so they are in the same frame. See the `coords` module and [`placed`](crate::placed).
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct Dimensions {
    pub content: Rect,
    pub padding: EdgeSizes,
    pub border: EdgeSizes,
    pub margin: EdgeSizes,
}

impl Dimensions {
    pub fn padding_box(&self) -> Rect {
        self.content.expanded_by(self.padding)
    }
    pub fn border_box(&self) -> Rect {
        self.padding_box().expanded_by(self.border)
    }
    pub fn margin_box(&self) -> Rect {
        self.border_box().expanded_by(self.margin)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DecorationKind {
    Underline,
    Overline,
    LineThrough,
}

/// One text decoration line of a fragment, spanning the fragment horizontally from `x` to
/// `x + width`. A line interrupted by `text-decoration-skip-ink` is several segments.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct DecorationLine {
    pub kind: DecorationKind,
    pub color: Color,
    /// `text-decoration-style`. `thickness` is the thickness of one stroke; a `Wavy` line
    /// occupies about three times it.
    pub style: lode_css::TextDecorationStyle,
    /// x of the segment's left edge, relative to the fragment's origin (its start on the
    /// line, `origin.x` of the fragment).
    pub x: f32,
    /// The width of the segment, px (the whole fragment without `text-decoration-skip-ink`).
    pub width: f32,
    /// y of the line's top edge, whole px, relative to the content-box origin of the box that
    /// holds the line.
    pub y: f32,
    /// At least 1 px, whole px.
    pub thickness: f32,
    /// How far below the first line of `Double` the second one begins, whole px.
    pub second: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HighlightSpan {
    pub start: f32,
    pub end: f32,
    pub style: std::sync::Arc<lode_css::HighlightStyle>,
}

/// A run of shaped text placed on a line.
#[derive(Clone, Debug, PartialEq)]
pub struct TextFragment {
    /// The text node the run came from.
    pub node: NodeId,
    /// The (whitespace-processed) text of this fragment, for tests and diagnostics. Shared:
    /// a reused block's fragments share it with the cached copy.
    pub text: std::sync::Arc<str>,
    pub font: FontId,
    pub font_size: f32,
    /// The colour of the fragment's glyph fill: `color`, unless `-webkit-text-fill-color`
    /// overrides it (`ComputedStyle::text_fill_color`). Decorations, emphasis marks and
    /// `text-shadow` keep their own colours (a `currentcolor` shadow resolves to `color`).
    pub color: Color,
    /// `-webkit-text-stroke-width` in px (`0` is no stroke), clamped to
    /// [`lode_css::MAX_TEXT_STROKE_WIDTH`]. The stroke is painted around the glyph outlines; it
    /// never changes line boxes or advances.
    pub stroke_width: f32,
    /// The resolved `-webkit-text-stroke-color` (`color` when it is `currentcolor`).
    pub stroke_color: Color,
    /// `paint-order`: whether the stroke paints before (under) or after (over) the fill.
    /// `markers` has no effect on HTML text.
    pub paint_order: lode_css::PaintOrder,
    /// The font palette that applies to this fragment's text: `font-palette` resolved against
    /// the matching `@font-palette-values` rule (CSS Fonts 4 §7.4). The painter draws COLR v0
    /// colour glyph layers with it; the default is the `normal` palette.
    pub font_palette: lode_css::ResolvedFontPalette,
    /// Pen start on the baseline, relative to the content-box origin of the box that holds the
    /// line.
    pub origin: Point,
    /// Glyphs; positions are relative to `origin` by accumulating `x_advance`. Shared like
    /// `text`.
    pub glyphs: std::sync::Arc<[ShapedGlyph]>,
    pub width: f32,
    /// Text decoration lines in effect for this fragment (propagated from ancestors per CSS
    /// Text Decoration 3), positioned from the fragment's own font. Position and thickness
    /// come from the font's `post`/`OS/2` metrics (em-based fallback), rounded to whole px with
    /// a 1 px minimum. Simplification: a decoration set on an ancestor uses each fragment's
    /// own font and size rather than the decorating box's.
    pub decorations: Vec<DecorationLine>,
    /// `text-shadow` layers in effect (inherited), first (topmost) to last; they also cover
    /// the decorations. A `None` colour is `currentcolor`, the fragment's `color`.
    pub shadows: Vec<lode_css::TextShadow>,
    /// Product of the `opacity` of the inline elements around this text (1 outside any); the
    /// opacity of block-level boxes is applied by the painter as a group.
    pub opacity: f32,
    /// `visibility` is `visible`; a hidden fragment keeps its place on the line but is not painted.
    pub visible: bool,
    /// `pointer-events` is not `none`: the fragment is a hit target.
    pub hittable: bool,
    /// Horizontal shear of a synthetic oblique (`font-style: italic | oblique`, see
    /// `FontStyle::skew`); 0 for upright text. Advances and `width` are those of the upright
    /// glyphs; painting skews the outlines about the baseline.
    pub skew: f32,
    /// `text-emphasis` marks over or under this fragment's characters, if it has any.
    pub emphasis: Option<Box<EmphasisMarks>>,
    /// The selected part of this fragment (set by the engine before painting; layout leaves it
    /// `None`). The painter draws the highlight behind the glyphs.
    pub selection: Option<TextSelection>,
    /// The find-in-page matches inside this fragment (set by the engine before painting; layout
    /// leaves it empty): disjoint, in order, each drawn as a highlight behind the glyphs and
    /// behind the selection's. Colours only; the text colour is never changed.
    pub find: Vec<TextSelection>,
    /// Low to high priority custom highlights, attached only during painting.
    pub custom: Option<std::sync::Arc<[HighlightSpan]>>,
    /// The line is the row of a selected option in a list box (`select` with `multiple`, or
    /// `size` above 1): the painter draws the selection highlight behind the row (set by
    /// layout, independent of the engine's document and field selection marks).
    pub option_selected: bool,
    /// The row of the hovered option in a list box: the painter draws the hover highlight
    /// behind the row (set by the engine before painting; layout leaves it `false`).
    pub option_hovered: bool,
    /// How the fragment is painted when it is in a vertical writing mode (`None` for horizontal
    /// text).
    pub vertical: Option<VerticalText>,
}

/// `text-shadow` layers for a fragment whose glyph fill colour is `style.text_fill_color()`: a
/// `currentcolor` shadow resolves to `color` (the property), not to `-webkit-text-fill-color`.
/// The style's vector is cloned unchanged when the fill colour is `color`.
pub(crate) fn fragment_shadows(style: &lode_css::ComputedStyle) -> Vec<lode_css::TextShadow> {
    if style.text_fill_color() == style.color {
        return style.text_shadow.clone();
    }
    style
        .text_shadow
        .iter()
        .map(|s| lode_css::TextShadow {
            color: s.color.or(Some(style.color)),
            ..*s
        })
        .collect()
}

/// How a text fragment of a vertical writing mode is painted (CSS Writing Modes 4 §5.1): each
/// glyph is either upright or rotated 90° clockwise.
#[derive(Clone, Debug, PartialEq)]
pub struct VerticalText {
    /// One flag per glyph of the fragment: `true` upright, `false` rotated 90° clockwise.
    pub upright: std::sync::Arc<[bool]>,
    /// Physical x of the centre of the line box (the column) the fragment is in, for upright
    /// glyphs, px.
    pub center: f32,
    /// `text-combine-upright: all`: scale of a horizontally combined run drawn in one em of
    /// the vertical line, `None` for ordinary vertical text.
    pub combined: Option<f32>,
    /// With `combined`: the natural advance of the pieces of the one-em cell before this
    /// fragment (the cell may span inline elements) and of the whole cell; `(0.0, 0.0)` when
    /// the fragment is the whole cell.
    pub combined_cell: (f32, f32),
}

/// The highlight behind a selected option row in a list box: the default document selection
/// colour, `#3390FF` at alpha 0.4.
pub const LIST_BOX_HIGHLIGHT: Color = Color {
    r: 0x33,
    g: 0x90,
    b: 0xFF,
    a: 0x66,
};

/// The highlight behind the hovered option row in a list box: the same blue at alpha 0.2.
pub const LIST_BOX_HOVER: Color = Color {
    r: 0x33,
    g: 0x90,
    b: 0xFF,
    a: 0x33,
};

/// The selected span of a [`TextFragment`]: a horizontal interval of the fragment and the
/// colours it is drawn with. A fragment holds glyphs of a single bidi level, so a selected range
/// of its characters is always one contiguous interval.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSelection {
    /// The selected text's shadow override, shared across fragments.
    pub shadows: Option<std::sync::Arc<[lode_css::TextShadow]>>,
    /// Start of the highlight, px from the fragment's `origin.x` (before `end`).
    pub start: f32,
    /// End of the highlight, px from `origin.x`.
    pub end: f32,
    /// Fill behind the glyphs.
    pub background: Color,
    /// Text colour inside the highlight; `None` keeps the fragment's own colour.
    pub color: Option<Color>,
}

/// One line box of an inline formatting context.
#[derive(Clone, Debug, PartialEq)]
pub struct LineBox {
    pub rect: Rect,
    /// y of the baseline, relative to the content-box origin of the box that holds the line.
    /// For a vertical column (`vertical`), x of the baseline instead.
    pub baseline: f32,
    /// The line is a vertical column (its baseline is on the physical x axis).
    pub vertical: bool,
    pub fragments: Vec<TextFragment>,
    /// Atomic inline-level boxes (`inline-block`) placed on this line, in tree
    /// order.
    pub atomics: Vec<AtomicInline>,
    /// The line's share of every inline element that paints a background or border, has another
    /// property that makes it a box of its own, or has no text or element in it (then
    /// [`InlineBoxFragment::silent`] unless it paints), outer
    /// elements first (tree order); see [`InlineBoxFragment`].
    pub inline_boxes: Vec<InlineBoxFragment>,
}

/// The line boxes of a [`LayoutBox`]: a list of its own, or one shared (reference counted) with
/// the layout block cache, which hands the same placed lines of a text block that did not move
/// to every pass (see `block_cache`). It reads as a `Vec<LineBox>`; a write through it copies a
/// shared list first, so a write never reaches the cache or another tree. Equality compares the
/// lines, not how they are held.
#[derive(Clone, Default)]
pub struct Lines(LinesRepr);

#[derive(Clone)]
enum LinesRepr {
    Own(Vec<LineBox>),
    Shared(std::sync::Arc<Vec<LineBox>>),
}

impl Default for LinesRepr {
    fn default() -> Self {
        LinesRepr::Own(Vec::new())
    }
}

impl Lines {
    pub(crate) fn shared(lines: std::sync::Arc<Vec<LineBox>>) -> Lines {
        Lines(LinesRepr::Shared(lines))
    }

    /// The shared list, when these lines are one.
    pub(crate) fn as_shared(&self) -> Option<&std::sync::Arc<Vec<LineBox>>> {
        match &self.0 {
            LinesRepr::Shared(a) => Some(a),
            LinesRepr::Own(_) => None,
        }
    }

    /// The atomic inline boxes of the lines, for writing. Lines without any are not written to,
    /// so walks that only descend into these boxes keep a shared list shared.
    pub fn atomics_mut(&mut self) -> impl Iterator<Item = &mut AtomicInline> {
        let any = self.iter().any(|l| !l.atomics.is_empty());
        let lines: &mut [LineBox] = if any { self } else { &mut [] };
        lines.iter_mut().flat_map(|l| l.atomics.iter_mut())
    }

    /// The lines as a list of their own (copied when shared).
    pub fn into_vec(self) -> Vec<LineBox> {
        match self.0 {
            LinesRepr::Own(v) => v,
            LinesRepr::Shared(a) => std::sync::Arc::unwrap_or_clone(a),
        }
    }
}

impl From<Vec<LineBox>> for Lines {
    fn from(v: Vec<LineBox>) -> Lines {
        Lines(LinesRepr::Own(v))
    }
}

/// The child boxes of a [`LayoutBox`]. Copies of a box share them, so keeping, reusing and
/// scrolling a layout costs what changes in it and not its size. It reads as a `Vec<LayoutBox>`;
/// a write through it copies a shared list first (one level: what is below stays shared until it
/// is written to), so walks that write should look before they borrow for writing.
#[derive(Clone, Default)]
pub struct Children(Option<std::sync::Arc<Kids>>);

#[derive(Clone, Default)]
struct Kids {
    boxes: Vec<LayoutBox>,
    marks: marks::Known,
}

static NO_CHILDREN: Vec<LayoutBox> = Vec::new();

impl Children {
    /// Whether both are the same list, not only equal ones.
    pub fn same(&self, other: &Children) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }

    /// The boxes as a list of their own (copied when shared).
    pub fn into_vec(self) -> Vec<LayoutBox> {
        self.0
            .map_or_else(Vec::new, |k| std::sync::Arc::unwrap_or_clone(k).boxes)
    }

    /// What is in the boxes, see the `marks` module.
    pub(crate) fn marks(&self) -> u8 {
        self.0.as_ref().map_or(0, |k| k.marks.get(&k.boxes))
    }
}

impl From<Vec<LayoutBox>> for Children {
    fn from(v: Vec<LayoutBox>) -> Children {
        // A leaf needs no allocation. A list with room for what is still to come keeps it.
        Children((v.capacity() != 0).then(|| {
            std::sync::Arc::new(Kids {
                boxes: v,
                marks: Default::default(),
            })
        }))
    }
}

impl FromIterator<LayoutBox> for Children {
    fn from_iter<I: IntoIterator<Item = LayoutBox>>(boxes: I) -> Children {
        Vec::from_iter(boxes).into()
    }
}

impl IntoIterator for Children {
    type Item = LayoutBox;
    type IntoIter = std::vec::IntoIter<LayoutBox>;
    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

impl<'a> IntoIterator for &'a Children {
    type Item = &'a LayoutBox;
    type IntoIter = std::slice::Iter<'a, LayoutBox>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Children {
    type Item = &'a mut LayoutBox;
    type IntoIter = std::slice::IterMut<'a, LayoutBox>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl std::ops::Deref for Children {
    type Target = Vec<LayoutBox>;
    fn deref(&self) -> &Vec<LayoutBox> {
        self.0.as_ref().map_or(&NO_CHILDREN, |k| &k.boxes)
    }
}

impl std::ops::DerefMut for Children {
    fn deref_mut(&mut self) -> &mut Vec<LayoutBox> {
        let kids = std::sync::Arc::make_mut(self.0.get_or_insert_default());
        kids.marks.forget();
        &mut kids.boxes
    }
}

impl PartialEq for Children {
    fn eq(&self, other: &Children) -> bool {
        self.same(other) || **self == **other
    }
}

impl std::fmt::Debug for Children {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

impl std::ops::Deref for Lines {
    type Target = Vec<LineBox>;
    fn deref(&self) -> &Vec<LineBox> {
        match &self.0 {
            LinesRepr::Own(v) => v,
            LinesRepr::Shared(a) => a,
        }
    }
}

impl std::ops::DerefMut for Lines {
    /// Makes a shared list one of its own first (a copy unless this is its last holder), so the
    /// write never reaches another holder.
    fn deref_mut(&mut self) -> &mut Vec<LineBox> {
        if matches!(self.0, LinesRepr::Shared(_))
            && let LinesRepr::Shared(a) = std::mem::take(&mut self.0)
        {
            self.0 = LinesRepr::Own(std::sync::Arc::unwrap_or_clone(a));
        }
        match &mut self.0 {
            LinesRepr::Own(v) => v,
            LinesRepr::Shared(a) => std::sync::Arc::make_mut(a),
        }
    }
}

impl PartialEq for Lines {
    fn eq(&self, other: &Lines) -> bool {
        **self == **other
    }
}

impl std::fmt::Debug for Lines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

impl<'a> IntoIterator for &'a Lines {
    type Item = &'a LineBox;
    type IntoIter = std::slice::Iter<'a, LineBox>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Lines {
    type Item = &'a mut LineBox;
    type IntoIter = std::slice::IterMut<'a, LineBox>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl IntoIterator for Lines {
    type Item = LineBox;
    type IntoIter = std::vec::IntoIter<LineBox>;
    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

/// The part of an inline element's box on one line (CSS 2.1 §10.8). With `box-decoration-break:
/// slice` its start edge (left padding, border) exists only on the element's first fragment and
/// its end edge only on the last; with `clone` every fragment has both. Only elements that paint
/// a background or border get one.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineBoxFragment {
    /// The element.
    pub node: NodeId,
    /// Tree order relative to the line's text: paint after the first `before_fragment` text
    /// fragments and before the rest (before any atomic inline at the same position).
    pub before_fragment: usize,
    /// Border box of this fragment, relative to the content-box origin of the box that holds
    /// the line: from the font's ascent above to its descent
    /// below the baseline (the content area), grown by the padding and border.
    pub rect: Rect,
    /// How far the baseline of its text is below the top of `rect`.
    pub above: f32,
    /// Border widths on this fragment (left / right are 0 on a fragment without that edge).
    pub border: EdgeSizes,
    pub background_color: Color,
    /// What painting needs besides a color and square borders: `Some` for an element with
    /// images, rounded corners, shadows, a mask or a clip path.
    pub look: Option<InlineLook>,
    pub border_color: lode_css::Edges<Color>,
    pub border_style: lode_css::Edges<lode_css::BorderStyle>,
    /// Product of the `opacity` of the element and the inline elements around it, applied to the
    /// background and border like [`TextFragment::opacity`].
    pub opacity: f32,
    /// The element's `visibility` is `visible`.
    pub visible: bool,
    /// The element's `pointer-events` is not `none`: the fragment is a hit target.
    pub hittable: bool,
    /// Nothing of it is drawn or hit: it only tells where the element is.
    pub silent: bool,
    /// The element's outline, drawn as one ring around this fragment (CSS UI 4 §4.1 allows a
    /// ring per line fragment). Elements with an outline get a fragment even without a
    /// background or border.
    pub outline: Option<InlineOutline>,
}

/// How an inline element with more than a color and square borders looks. The style is shared by
/// its fragments.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineLook {
    pub style: SharedStyle,
    /// The resolved padding of the whole element (also on a fragment without that edge).
    pub padding: EdgeSizes,
    /// For one of several fragments of a box that `box-decoration-break: slice` cuts: the width
    /// of what is to the left of this one when all are put on one line, and that of all of them.
    pub slice: Option<(f32, f32)>,
}

/// The outline of an inline element, as painted around each of its line fragments. The style is
/// resolved: `outline-style: auto` is stored as `Solid`, `lode_css::FOCUS_RING_WIDTH` px wide in
/// `lode_css::FOCUS_RING_COLOR` (see `ComputedStyle::used_outline`).
#[derive(Clone, Debug, PartialEq)]
pub struct InlineOutline {
    pub width: f32,
    pub offset: f32,
    pub style: lode_css::BorderStyle,
    pub color: Color,
    /// The element's `border-radius`, resolved against each fragment's border box.
    pub radius: lode_css::BorderRadius,
    /// The element's `corner-shape`, applied to the outline corners.
    pub corner_shape: lode_css::CornerShapes,
}

/// An atomic inline-level box placed on a line.
#[derive(Clone, Debug, PartialEq)]
pub struct AtomicInline {
    /// Tree order relative to the line's text: the box comes after the first
    /// `before_fragment` fragments and before the rest (paint in that order).
    pub before_fragment: usize,
    /// The box (kind [`BoxKind::InlineBlock`]), positioned relative to the content-box origin of
    /// the box that holds the line.
    pub layout: LayoutBox,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BoxKind {
    /// A block box generated by an element (`display: block | list-item`), or the root.
    Block,
    /// A block wrapping inline content that sits beside block siblings.
    AnonymousBlock,
    /// An `inline-block` box: atomic on its line, a block container inside.
    InlineBlock,
}

/// A block-level box. Inline content is flattened into `lines`; a box has
/// either in-flow block `children` or `lines`, never both. The exception is out-of-flow boxes
/// (`position: absolute | fixed`), which are appended to `children` of their containing block.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutBox {
    pub kind: BoxKind,
    /// The generating element (`None` for anonymous boxes).
    pub node: Option<NodeId>,
    /// The position of the box in the document's tree order (CSS 2.1 Appendix E): a key that
    /// grows with the document order of the generating element, its `::before` just after it and
    /// its `::after` after its last descendant. Layout appends out-of-flow boxes after the
    /// in-flow ones of their containing block, so the order of `children` is not the tree
    /// order; painting sorts the positioned boxes of a stacking context by this key. 0 for
    /// anonymous and synthetic boxes (never layered) and in hand-built trees.
    pub order: BoxOrder,
    /// Boxed to keep `LayoutBox` small; `ComputedStyle` is large.
    pub style: SharedStyle,
    pub dimensions: Dimensions,
    pub children: Children,
    pub lines: Lines,
    /// The outside list marker of a `display: list-item` box (`None` for
    /// `list-style-type: none` and for other boxes).
    pub marker: Option<ListMarker>,
    /// The content of a replaced element (`<img>`): its content box ([`Dimensions::content`])
    /// shows this instead of children or lines. `None` for every other box.
    pub replaced: Option<ReplacedContent>,
    /// The used tracks of a grid container (`None` for every other box), for scripts that ask.
    pub tracks: Option<std::sync::Arc<GridTracks>>,
}

/// Where a box is in the document's tree order, see [`LayoutBox::order`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoxOrder {
    pub key: u32,
    /// The element whose pseudo-element the box is, for those that have a box of their own.
    /// It is what a pointer over the box is over.
    pub pseudo: Option<NodeId>,
    /// Which pseudo-element generated the box, when [`Self::pseudo`] names its element.
    pub pseudo_kind: Option<lode_css::PseudoElement>,
}

impl From<u32> for BoxOrder {
    fn from(key: u32) -> BoxOrder {
        BoxOrder {
            key,
            pseudo: None,
            pseudo_kind: None,
        }
    }
}

/// The used track sizes of a grid container, implicit tracks included.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridTracks {
    /// `None` when the grid is a subgrid in the axis.
    pub columns: Option<AxisTracks>,
    pub rows: Option<AxisTracks>,
}

/// The tracks of one axis of a grid container.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AxisTracks {
    /// 0 for a collapsed track of `repeat(auto-fit)`.
    pub sizes: Vec<f32>,
    /// How many implicit tracks are before the explicit ones.
    pub lead: usize,
    /// How often `repeat(auto-fill)` or `repeat(auto-fit)` repeats its tracks.
    pub repeats: usize,
}

/// The result of laying out a document.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutTree {
    /// The box of the root element (`<html>`); `None` for a document without one
    /// or with `display: none` on the root.
    pub root: Option<LayoutBox>,
    pub viewport: Size,
    /// Height of the laid-out content (at least the viewport height).
    pub document_height: f32,
    /// Width of the laid-out content (at least the viewport width): the right edge of the
    /// viewport's scrollable overflow area (see [`scrollable_area`]). A box's used width alone
    /// would not grow it, since it fits its containing block; out-of-flow boxes and over-wide
    /// content overflow it.
    pub document_width: f32,
    /// Canvas background, propagated from the root element or `<body>` per CSS
    /// Backgrounds 3 §2.11.2 (transparent when neither sets one, or when the root
    /// generates no box). The box whose background was propagated (the root box,
    /// or the `<body>` box when the root is a transparent `html`) has its
    /// `style.background_color` set to transparent in this tree when it has no
    /// image layers, so painting the canvas and then the boxes never paints that
    /// colour twice. With image layers the root box keeps the colour as the
    /// bottom layer of `background-blend-mode`, and painting skips the colour of
    /// the root box (the canvas colour is already painted behind it).
    pub canvas_background: Color,
    /// The scroll offsets [`apply_scroll`] moved the content of containers by (clamped, non-zero
    /// ones only; empty for an unscrolled layout). Painting needs them to place
    /// `background-attachment: local` layers (see [`scrollable_area`]).
    pub scroll_offsets: NodeMap<(f32, f32)>,
    /// Kept for [`repaint_styles`]; the default will do.
    pub tree_order: TreeOrder,
}

/// Lays out the document for a viewport. Never panics on any DOM/style input.
pub fn layout(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    fonts: &lode_text::FontContext,
    viewport: Size,
) -> LayoutTree {
    layout_with(doc, styles, fonts, viewport, None)
}

/// [`layout`] that reuses and fills `cache`: shaped text that does not depend on the width is
/// kept between calls, so laying out the same document again (a resize) shapes nothing that is
/// unchanged. The tree is identical to the one [`layout`] returns, whatever the cache holds
/// (an entry is used only for exactly the text and font it was made for, see [`LayoutCache`]).
/// Use one cache per document and one `FontContext` for its whole life; clear it when the
/// document is rebuilt.
pub fn layout_cached(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    fonts: &lode_text::FontContext,
    viewport: Size,
    cache: &LayoutCache,
) -> LayoutTree {
    layout_with(doc, styles, fonts, viewport, Some(cache))
}

/// [`layout`] or, with a cache, [`layout_cached`], that also times the stages of the pass (see
/// [`LayoutTimings`]). For benchmarks and `lode-shell --timings`; the tree is identical to the
/// one without timing.
pub fn layout_timed(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    fonts: &lode_text::FontContext,
    viewport: Size,
    cache: Option<&LayoutCache>,
) -> (LayoutTree, LayoutTimings) {
    let began = timing::start();
    let tree = layout_with(doc, styles, fonts, viewport, cache);
    (tree, timing::finish(began))
}

/// [`layout_timed`] with the decoded images of the document's `<img>` elements: `images` maps an
/// `<img>` element to its image (an `<img>` without an entry is a broken image: a replaced box
/// that paints nothing and has no natural size). The tree equals [`layout`]'s for a document
/// without `<img>`.
pub fn layout_with_images(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    fonts: &lode_text::FontContext,
    viewport: Size,
    cache: Option<&LayoutCache>,
    images: &ImageMap,
) -> (LayoutTree, LayoutTimings) {
    let began = timing::start();
    let tree = layout_images(doc, styles, fonts, viewport, cache, images);
    (tree, timing::finish(began))
}

/// [`layout`] over any text system (unit tests use deterministic fake fonts).
pub(crate) fn layout_with<T: TextSystem>(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    text: &T,
    viewport: Size,
    cache: Option<&LayoutCache>,
) -> LayoutTree {
    layout_images(doc, styles, text, viewport, cache, &ImageMap::new())
}

/// [`layout_with`] with the images of `<img>` elements.
pub(crate) fn layout_images<T: TextSystem>(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    text: &T,
    viewport: Size,
    cache: Option<&LayoutCache>,
    images: &ImageMap,
) -> LayoutTree {
    let viewport = Size {
        width: non_negative(viewport.width),
        height: non_negative(viewport.height),
    };
    // `scrollbar-gutter: stable` on the root element reserves its gutter in the viewport
    // (the initial containing block and the root's containing block): the viewport's content
    // and positioned boxes start after the left gutter and end before the right one.
    let [gl, gr, gt, gb] = doc
        .document_element()
        .and_then(|r| styles.get(r))
        .map_or([0.; 4], scroll::scrollbar_gutters);
    let gutter_top = gt.min(viewport.height);
    let inner_height = non_negative(viewport.height - gutter_top - gb);
    let gutter_left = gl.min(viewport.width);
    let gutter_right = gr.min(non_negative(viewport.width - gutter_left));
    let inner_width = non_negative(viewport.width - gutter_left - gutter_right);
    let built = {
        let _t = timing::scope(timing::Stage::BoxGen);
        box_gen::build_root(
            doc,
            styles,
            images,
            cache.and_then(|c| c.blocks.as_ref()),
            cache.and_then(|c| c.boxes.as_ref()),
        )
    };
    let mut root = built.and_then(|(mut root_box, mut layers)| {
        propagate_overflow_boxes(doc, styles, &mut root_box);
        multicol::promote_spanners(&mut root_box);
        for layer in &mut layers {
            multicol::promote_spanners(layer);
        }
        let cb = ContainingBlock {
            x: gutter_left,
            width: inner_width,
            height: Some(inner_height),
            rtl: false,
            justify_items: lode_css::AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        if let Some(subtrees) = cache.and_then(|c| c.subtrees.as_ref()) {
            let roots: Vec<&box_gen::BoxNode> =
                std::iter::once(&root_box).chain(layers.iter()).collect();
            let viewport = (viewport.height, inner_width);
            subtrees
                .borrow_mut()
                .begin(doc, styles, &roots, viewport, images);
        }
        let engine = BlockLayout {
            doc,
            styles,
            text,
            images,
            cache,
            pass: (cache.and_then(|c| c.boxes.as_ref())).map_or(0, |b| b.borrow().pass),
            abs_count: std::cell::Cell::new(0),
            anchor_work: std::cell::Cell::new(block::MAX_ANCHOR_WORK),
            position_try_layouts: std::cell::Cell::new(block::MAX_POSITION_TRY_LAYOUTS),
            style_overrides: Default::default(),
            inline_box_budget: std::cell::Cell::new(inline::MAX_INLINE_BOX_FRAGMENTS),
            floats: Default::default(),
            following: std::cell::Cell::new(None),
            adjoining: std::cell::Cell::new(0),
            float_relayouts: std::cell::Cell::new(block::MAX_FLOAT_RELAYOUTS),
            flex_budget: std::cell::Cell::new(flex::MAX_FLEX_RELAYOUTS),
            block_layouts: std::cell::Cell::new(0),
            blocks_begun: std::cell::Cell::new(0),
            flex_relayout_work: std::cell::Cell::new(flex::MAX_FLEX_RELAYOUT_WORK),
            table_cache: Default::default(),
            heights_from: Default::default(),
            intrinsics: Default::default(),
            item_sizes: Default::default(),
            grid_relayout_work: std::cell::Cell::new(grid::MAX_GRID_RELAYOUT_WORK),
            grid_track_budget: std::cell::Cell::new(grid::MAX_GRID_TRACK_BUDGET),
            grid_measure_work: std::cell::Cell::new(grid::MAX_GRID_MEASURE_WORK),
            grid_measure_depth: std::cell::Cell::new(0),
            subgrid: Default::default(),
            icb_height: inner_height,
            icb_width: inner_width,
            vertical_depth: std::cell::Cell::new(0),
            vertical_mode: std::cell::Cell::new(None),
            vertical_orthogonal: Default::default(),
        };
        // Out-of-flow boxes without a positioned ancestor, and every `fixed` one, use the
        // initial containing block (the viewport at the canvas origin).
        let icb = Rect {
            x: gutter_left,
            y: gutter_top,
            width: inner_width,
            height: inner_height,
        };
        let (mut laid_out, pending) = if box_gen::is_out_of_flow(&root_box.style) {
            // A positioned root element is laid out against the initial containing block like
            // any other out-of-flow box (CSS 2.1 §10.1).
            match engine.resolve_abs(block::PendingAbs::new(&root_box, 0.0, 0.0), icb, None, None) {
                Some(result) => (result.layout, result.abs),
                None => return None,
            }
        } else {
            let r = engine.layout_block(
                &root_box,
                cb,
                gutter_top,
                CollapsedMargin::default(),
                Flow::Root,
            );
            let mut b = r.layout;
            block::apply_relative(&mut b, cb);
            (b, r.abs)
        };
        engine.claim(
            pending,
            icb,
            None,
            block::ClaimTarget::Box(&mut laid_out),
            true,
        );
        for layer in &layers {
            engine.claim(
                vec![block::PendingAbs::new(layer, 0., 0.)],
                icb,
                None,
                block::ClaimTarget::Box(&mut laid_out),
                true,
            );
        }
        match cache.and_then(|cache| cache.blocks.as_ref()) {
            Some(blocks) => coords::make_relative(&mut laid_out, Some(&mut blocks.borrow_mut())),
            None => coords::make_relative(&mut laid_out, None),
        }
        if let Some(cache) = cache {
            cache.laid_out_blocks.set(engine.blocks_begun.get());
            // The boxes are kept for the next pass.
            if let Some(kept) = &cache.boxes {
                drop(engine);
                layers.push(root_box);
                kept.borrow_mut().keep(layers, doc, styles);
            }
        }
        Some(laid_out)
    });
    if let Some(blocks) = cache.and_then(|cache| cache.blocks.as_ref()) {
        blocks.borrow_mut().finish_pass();
    }
    if let Some(subtrees) = cache.and_then(|c| c.subtrees.as_ref()) {
        subtrees.borrow_mut().finish();
    }
    let canvas_background = match root.as_mut() {
        Some(r) => propagate_background(doc, styles, r),
        // A `display: none` root generates no box, but its background still colours the canvas
        // (the WPT `root-box-003` behaviour; the `<body>` is not consulted: it has no box).
        None => doc
            .document_element()
            .and_then(|r| styles.get(r))
            .map(|s| s.background_color)
            .unwrap_or(Color::TRANSPARENT),
    };
    let (document_width, document_height) = document_size(root.as_ref(), viewport);
    LayoutTree {
        root,
        viewport,
        document_height,
        document_width,
        canvas_background,
        scroll_offsets: Default::default(),
        tree_order: Default::default(),
    }
}

/// The size of the scrollable overflow area of the viewport. A definite root height (often 100%)
/// can be shorter than its contents: the margin box of the root counts as well as what overflows
/// it.
pub(crate) fn document_size(root: Option<&LayoutBox>, viewport: Size) -> (f32, f32) {
    let (right, bottom) = root.map_or((0., 0.), |r| {
        let m = r.dimensions.margin_box();
        let bottom = m.y + m.height;
        scroll::content_extent(r, content_origin(r, Point::default()))
            .map_or((0., bottom), |far| (far.x, bottom.max(far.y)))
    });
    (
        viewport.width.max(non_negative(right)),
        viewport.height.max(non_negative(bottom)),
    )
}

/// The content-box size `(node, width, height)` of every size query container (`container-type`
/// with `size` or `inline-size`) that generated a box, in tree order. Feed it to
/// [`lode_css::ContainerSizes`] for the next style pass (CSS Containment 3 §5). The height of an
/// `inline-size` container is 0, so that styles that only its height tells apart are the same.
/// Iterative.
pub fn container_sizes(tree: &LayoutTree) -> Vec<(NodeId, f32, f32)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack: Vec<&LayoutBox> = marks::root(tree, marks::SIZES).into_iter().collect();
    while let Some(b) = stack.pop() {
        if let Some(n) = b.node
            && b.style.container_type.has_size_query()
            && seen.insert(n)
        {
            let c = b.dimensions.content;
            // Nothing can ask an `inline-size` container for its height.
            let size = b.style.container_type.has_full_size();
            out.push((n, c.width, if size { c.height } else { 0.0 }));
        }
        stack.extend(marks::atomics(b, marks::SIZES));
        stack.extend(marks::children(b, marks::SIZES).rev());
    }
    out
}

/// The distinct `background-image: url()` strings of the boxes of `tree` (as written in the
/// styles, see [`lode_css::ComputedStyle::background_urls`]), the source of `border-image`
/// (see [`lode_css::BorderImage::source_url`]) and the images of `mask-image` (see
/// [`lode_css::MaskLayerStyle::url`]), in tree order. At most `max` are returned (the rest is
/// dropped). Iterative.
pub fn background_urls(tree: &LayoutTree, max: usize) -> Vec<std::sync::Arc<str>> {
    let mut out: Vec<std::sync::Arc<str>> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |url: &std::sync::Arc<str>| {
        if out.len() < max && seen.insert(std::sync::Arc::clone(url)) {
            out.push(std::sync::Arc::clone(url));
        }
    };
    let mut stack: Vec<&LayoutBox> = marks::root(tree, marks::IMAGES).into_iter().collect();
    while let Some(b) = stack.pop() {
        let marker = b.marker.as_ref().and(b.style.list_style_image.as_ref());
        b.style
            .background_urls
            .iter()
            .flatten()
            .chain(marker)
            .chain(b.style.cursor_images.iter().map(|c| &c.url))
            .chain(b.style.content_image())
            .chain(b.style.border_image.source_url.iter())
            .chain(b.style.mask_border.source_url.iter())
            .chain(b.style.mask.iter().filter_map(|l| l.url.as_ref()))
            .for_each(&mut add);
        for line in &b.lines {
            for look in line.inline_boxes.iter().filter_map(|i| i.look.as_ref()) {
                let s = &look.style;
                s.background_urls
                    .iter()
                    .flatten()
                    .chain(s.mask.iter().filter_map(|l| l.url.as_ref()))
                    .chain(s.border_image.source_url.iter())
                    .for_each(&mut add);
            }
        }
        stack.extend(marks::atomics(b, marks::IMAGES));
        stack.extend(marks::children(b, marks::IMAGES).rev());
    }
    out
}

/// The distinct `shape-outside: url()` strings of the boxes of `tree` (see
/// [`lode_css::ShapeOutsideImage::Url`]), in tree order, at most `max`. Iterative.
pub fn shape_outside_urls(tree: &LayoutTree, max: usize) -> Vec<std::sync::Arc<str>> {
    let mut out: Vec<std::sync::Arc<str>> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |style: &lode_css::ComputedStyle| {
        if out.len() < max
            && let Some(lode_css::ShapeOutsideImage::Url(url)) = style
                .shape_outside
                .as_deref()
                .and_then(|s| s.image.as_ref())
            && seen.insert(std::sync::Arc::clone(url))
        {
            out.push(std::sync::Arc::clone(url));
        }
    };
    let mut stack: Vec<&LayoutBox> = marks::root(tree, marks::IMAGES).into_iter().collect();
    while let Some(b) = stack.pop() {
        add(&b.style);
        for line in &b.lines {
            for look in line.inline_boxes.iter().filter_map(|i| i.look.as_ref()) {
                add(&look.style);
            }
        }
        stack.extend(marks::atomics(b, marks::IMAGES));
        stack.extend(marks::children(b, marks::IMAGES).rev());
    }
    out
}

/// The line metrics of a list marker's text in CSS px: its ascent above and descent below the
/// baseline, and the used line height. Used by `getComputedStyle` for the size of `::marker`.
pub fn marker_text_metrics(
    fonts: &lode_text::FontContext,
    style: &lode_css::ComputedStyle,
) -> (f32, f32, f32) {
    let m = crate::inline::vertical_metrics(fonts, style);
    (finite(m.above), finite(m.below), finite(m.line_height))
}

/// The URLs of the images in `content` that have a box in `tree`, at most `max`. The layout depends
/// on the sizes of these images (see [`ImageMap::urls`]). Iterative.
pub fn content_urls(tree: &LayoutTree, max: usize) -> Vec<std::sync::Arc<str>> {
    let mut out = Vec::new();
    let mut stack: Vec<&LayoutBox> = marks::root(tree, marks::IMAGES).into_iter().collect();
    while let Some(b) = stack.pop() {
        if out.len() == max {
            break;
        }
        out.extend(b.style.content_image().cloned());
        if b.marker.is_some() {
            out.extend(b.style.list_style_image.clone());
        }
        stack.extend(marks::atomics(b, marks::IMAGES));
        stack.extend(marks::children(b, marks::IMAGES));
    }
    out
}

/// The inline `<svg>` elements that have a box in `tree`, at most `max`, with the size of their
/// content box.
pub fn svg_boxes(tree: &LayoutTree, max: usize) -> Vec<(NodeId, (f32, f32))> {
    let mut out = Vec::new();
    let mut stack: Vec<&LayoutBox> = marks::root(tree, marks::SVG).into_iter().collect();
    while let Some(b) = stack.pop() {
        if out.len() == max {
            break;
        }
        if let (Some(node), true) = (b.node, b.replaced.as_ref().is_some_and(|r| r.svg.is_some())) {
            let c = b.dimensions.content;
            out.push((node, (c.width, c.height)));
        }
        stack.extend(marks::atomics(b, marks::SVG));
        stack.extend(marks::children(b, marks::SVG).rev());
    }
    out
}

/// CSS Overflow 3 §3.3: the root's `overflow` (else, for an HTML root, the `<body>`'s) belongs
/// to the viewport, which is the only thing that scrolls here, so the box that supplied it
/// computes to `visible` in this tree and does not clip. Done on the box tree before layout:
/// that box must not lay out as a scroll container either (a `<body>` with `overflow: hidden`
/// would otherwise establish a block formatting context and stop its margins from collapsing).
fn propagate_overflow_boxes(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    root_box: &mut box_gen::BoxNode,
) {
    if root_box.style.overflow_x.clips() || root_box.style.overflow_y.clips() {
        root_box.style.overflow_x = Overflow::Visible;
        root_box.style.overflow_y = Overflow::Visible;
        return;
    }
    if let Some(root) = doc.document_element()
        && doc.is_element(root, "html")
        && let Some(body) = doc.body()
        && styles
            .get(body)
            .is_some_and(|s| s.overflow_x.clips() || s.overflow_y.clips())
        && let box_gen::BoxContent::Blocks(children) = &mut root_box.content
        && let Some(b) = children.iter_mut().find(|b| b.node == Some(body))
    {
        b.style.overflow_x = Overflow::Visible;
        b.style.overflow_y = Overflow::Visible;
    }
}

/// Moves a laid-out box and everything in it (children, lines, fragments, decorations, atomic
/// inlines and list markers) by (`dx`, `dy`), in document coordinates: only used by the layout
/// algorithms before [`coords::make_relative`] runs. Iterative, so depth costs no stack.
pub(crate) fn translate(b: &mut LayoutBox, dx: f32, dy: f32) {
    let (dx, dy) = (finite(dx), finite(dy));
    let shift = |b: &mut LayoutBox| {
        b.dimensions.content.x = finite(b.dimensions.content.x + dx);
        b.dimensions.content.y = finite(b.dimensions.content.y + dy);
        coords::shift_own_content(b, dx, dy, true);
    };
    // A box without boxes inside (a text block) needs no stack.
    if b.children.is_empty() && b.lines.iter().all(|l| l.atomics.is_empty()) {
        shift(b);
        return;
    }
    let mut stack: Vec<&mut LayoutBox> = vec![b];
    while let Some(b) = stack.pop() {
        shift(b);
        let LayoutBox {
            children, lines, ..
        } = b;
        for line in lines.iter_mut() {
            stack.extend(line.atomics.iter_mut().map(|a| &mut a.layout));
        }
        stack.extend(children.iter_mut());
    }
}

/// [`translate`] for line boxes and the atomic inlines in them.
pub(crate) fn translate_lines(lines: &mut [LineBox], dy: f32) {
    coords::shift_lines(lines, 0.0, finite(dy));
    for a in lines.iter_mut().flat_map(|l| l.atomics.iter_mut()) {
        translate(&mut a.layout, 0.0, dy);
    }
}

/// CSS Backgrounds 3 §2.11.2: picks the canvas background (the root's, else, when the root has
/// no background colour and no image and is an HTML root, the `<body>`'s, else white) and moves
/// it off the box that supplied it so it is not painted a second time.
///
/// The colour is returned. The images stay on the root box: the painter draws a root box's
/// background images over the whole canvas, positioned in the root element's box. A `<body>`
/// image layer list is therefore moved onto the root box (whose own list is empty then).
fn propagate_background(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    root_box: &mut LayoutBox,
) -> Color {
    let visible = |n: NodeId| {
        styles
            .get(n)
            .filter(|s| s.display != lode_css::Display::None)
    };
    let has_background = |s: &ComputedStyle| {
        !s.background_color.is_transparent() || lode_css::paints_background_image(s)
    };
    let Some(root) = doc.document_element() else {
        return Color::TRANSPARENT;
    };
    if visible(root).is_some_and(has_background) {
        let c = root_box.style.background_color;
        // With image layers the colour stays on the box as the bottom layer of
        // `background-blend-mode`; painting skips it for the root box (the canvas
        // colour is already painted behind it). Without images it is cleared so the
        // canvas colour is never painted twice.
        if !lode_css::paints_background_image(&root_box.style) {
            root_box.style.background_color = Color::TRANSPARENT;
        }
        return c;
    }
    if doc.is_element(root, "html")
        && let Some(body) = doc.body()
        && visible(body).is_some_and(has_background)
        && let Some(b) = root_box.children.iter_mut().find(|b| b.node == Some(body))
    {
        let c = b.style.background_color;
        b.style.background_color = Color::TRANSPARENT;
        root_box.style.background_image = std::mem::take(&mut b.style.background_image);
        root_box.style.background_urls = std::mem::take(&mut b.style.background_urls);
        root_box.style.background_sets = std::mem::take(&mut b.style.background_sets);
        root_box.style.background_layers = std::mem::take(&mut b.style.background_layers);
        // As for the root's own background above: keep the colour as the bottom layer of
        // blended image layers.
        if lode_css::paints_background_image(&root_box.style) {
            root_box.style.background_color = c;
        }
        return c;
    }
    Color::TRANSPARENT
}
