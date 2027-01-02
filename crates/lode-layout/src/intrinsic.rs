//! Intrinsic widths (CSS Sizing 3 §5): the min-content and max-content widths
//! that shrink-to-fit (CSS 2.1 §10.3.9 via §10.3.5) needs for `inline-block`.
//!
//! - Inline content: the max-content width is the widest line when lines break
//!   only at forced breaks; the min-content width is the widest piece between
//!   two soft wrap opportunities (trailing collapsible spaces excluded). Text is
//!   measured exactly as line breaking shapes it (per segment and run), so a
//!   box sized to its max-content width keeps its text on one line.
//! - The start and end edges (padding, border, margin) of an inline element with its own box
//!   add to the widths exactly where inline layout puts them (percentages count 0).
//! - An atomic inline contributes its outer min-content width to the
//!   min-content measure and its outer max-content width to the max-content
//!   measure.
//! - A grid container is as wide as its columns sized under a min-content / max-content
//!   constraint (see [`crate::grid`]).
//! - Block content: the widest outer contribution of the child boxes. A flex container in a row
//!   adds its items' contributions and column gaps instead (flex factors and `flex-basis` are
//!   not considered); a wrapping one is only as narrow as its widest item.
//! - A table's content measure is its columns' min / max widths plus `border-spacing`, or its
//!   widest caption (see [`crate::table`]); its definite `width` never goes below the minimum.
//! - Outer contributions add padding, border and margins; a definite `width`
//!   replaces the content measure; `min-width` / `max-width` clamp it;
//!   `box-sizing` is honoured. The containing block is unknown here (CSS
//!   Sizing 3 §5.2.1), so percentage widths (and `calc()` with a percentage)
//!   act as `auto`, percentage limits are ignored and percentage padding and
//!   margins resolve against 0.
//!
//! Cost: each `inline-block` memoizes its content measure in its
//! [`AtomicItem`], and boxes that are not atomic are measured only as part of
//! their nearest atomic ancestor, which happens once. Every box and text run is
//! therefore measured at most once per layout, so nesting cannot make this
//! super-linear, and recursion depth is bounded by the box tree depth (at most
//! [`crate::MAX_DEPTH`]).

use lode_dom::NodeId;
use lode_text::FontId;

use crate::block::{BlockLayout, clamp_size, horizontal_edges, resolve_margin, width_sizes};
use crate::box_gen::{AtomicItem, BoxContent, BoxNode, InlineItem};
use crate::inline::{
    break_cuts, cluster_widths, edge_widths, hyphen_run, resolve_indent, tabbed_width,
};
use crate::subtree::KeptWidths;
use crate::text_system::{
    MAX_COORD, TextSystem, emoji_variant, finite, non_negative, seam_kern, select_font,
    used_font_size,
};
use crate::whitespace::{Mark, Paragraph, Run, SMALL_CAPS_SCALE, Styling, process_with_trim};
use lode_css::{
    ComputedStyle, Display, FlexDirection, FlexWrap, Gap, LengthPercentage, LineBreak,
    OverflowWrap, SharedStyle,
};

/// Min-content and max-content widths (px, `min <= max`).
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub(crate) struct Intrinsic {
    pub min: f32,
    pub max: f32,
}

impl Intrinsic {
    pub(crate) fn new(min: f32, max: f32) -> Self {
        let min = non_negative(min);
        Intrinsic {
            min,
            max: non_negative(max).max(min),
        }
    }

    fn union(self, other: Intrinsic) -> Self {
        Intrinsic::new(self.min.max(other.min), self.max.max(other.max))
    }
}

/// A `column-gap` for intrinsic sizing: a percentage cannot be resolved here and counts 0.
fn gap_px(g: &Gap) -> f32 {
    match *g {
        Gap::Size(LengthPercentage::Px(p)) => non_negative(p),
        Gap::Size(LengthPercentage::Calc(ref c)) => non_negative(c.resolve(0.0)),
        _ => 0.0,
    }
}

/// Outer (margin-box) contributions of a box whose content measures `content`
/// (only evaluated when the box has no definite width).
pub(crate) fn outer(style: &ComputedStyle, content: impl Fn() -> Intrinsic) -> Intrinsic {
    let edges = horizontal_edges(style, 0.0);
    let margins = resolve_margin(&style.margin.left, 0.0).unwrap_or(0.0)
        + resolve_margin(&style.margin.right, 0.0).unwrap_or(0.0);
    // Keywords use the box's own content measure; `fit-content` has no available space here and
    // acts as `auto`, `fit-content(L)` as the definite width it resolves to.
    let sizes = width_sizes(
        style,
        None,
        edges,
        None,
        style.size_keywords.any().then(&content),
        margins,
    );
    let limits = (sizes.min.unwrap_or(0.0), sizes.max.unwrap_or(MAX_COORD));
    let inner = match sizes.width {
        // A table is never narrower than its min-content width (CSS 2.1 §17.5.2.2).
        Some(w) if style.display.is_table() => {
            let w = w.max(content().min);
            Intrinsic::new(w, w)
        }
        Some(w) => Intrinsic::new(w, w),
        None => content(),
    };
    let out = |v: f32| non_negative(finite(clamp_size(v, limits) + edges + margins));
    Intrinsic::new(out(inner.min), out(inner.max))
}

/// How many boxes with an `auto` height are looked through for a flex container that stretches
/// them.
const MAX_STRETCHED: usize = 4;

/// The height of the content box of a containing block.
#[derive(Clone, Copy)]
enum Height {
    Px(f32),
    Auto,
    Percent,
    /// It is not the box's own `height` that counts.
    Unknown,
}

/// What the style of a box says about its height; `base` is what a percentage is of.
fn own_height(style: &ComputedStyle, base: Option<f32>) -> Height {
    use lode_css::LengthPercentageAuto::{Auto, Px};
    // The rows of a grid and of a table have heights of their own.
    if style.display.is_table()
        || style.display.is_table_internal()
        || (style.is_grid_layout() && !style.grid_template_rows.is_empty())
        || style.size_keywords.any()
    {
        return Height::Unknown;
    }
    let edges = crate::aspect::vertical_edges(style, 0.0);
    let size = |v: &lode_css::LengthPercentageAuto| {
        crate::block::content_size(v, base, edges, style.box_sizing)
    };
    let low = size(&style.min_height).unwrap_or(0.0);
    match style.height {
        Auto if low > 0.0 => Height::Unknown,
        Auto => Height::Auto,
        Px(_) => size(&style.height).map_or(Height::Unknown, |h| {
            Height::Px(h.min(size(&style.max_height).unwrap_or(MAX_COORD)).max(low))
        }),
        _ if matches!(
            style.position,
            lode_css::Position::Absolute | lode_css::Position::Fixed
        ) =>
        {
            Height::Unknown
        }
        _ => size(&style.height).map_or(Height::Percent, |h| {
            Height::Px(h.min(size(&style.max_height).unwrap_or(MAX_COORD)).max(low))
        }),
    }
}

/// The height of the content of `item`, whose `height` is `auto`, in `container`, whose content
/// is `room` high: a row of flex items stretches them.
fn stretched(item: &ComputedStyle, container: &ComputedStyle, room: f32) -> Height {
    use lode_css::{AlignItems, Position};
    if matches!(item.position, Position::Absolute | Position::Fixed) || container.is_grid_layout() {
        return Height::Unknown;
    }
    if !matches!(container.display, Display::Flex | Display::InlineFlex) {
        return Height::Auto;
    }
    let row = matches!(
        container.flex_direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    if !row {
        return if item.flex_grow > 0.0 {
            Height::Unknown
        } else {
            Height::Auto
        };
    }
    let align = item.align_self.unwrap_or(container.align_items);
    let margins = (
        resolve_margin(&item.margin.top, 0.0),
        resolve_margin(&item.margin.bottom, 0.0),
    );
    match margins {
        (Some(top), Some(bottom))
            if align == AlignItems::Stretch && container.flex_wrap == FlexWrap::NoWrap =>
        {
            let edges = crate::aspect::vertical_edges(item, 0.0);
            Height::Px(non_negative(finite(room - top - bottom - edges)))
        }
        _ if align == AlignItems::Stretch => Height::Unknown,
        _ => Height::Auto,
    }
}

/// Whether `b` is a replaced element with a percentage height or limit of its height.
#[inline(never)]
fn percent_height(b: &BoxNode) -> bool {
    use lode_css::LengthPercentageAuto::{Calc, Percent};
    b.replaced().is_some()
        && [&b.style.height, &b.style.min_height, &b.style.max_height]
            .iter()
            .any(|v| matches!(v, Percent(_) | Calc(_)))
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// Min-/max-content widths of an `inline-block`'s content box (memoized).
    pub fn atomic_content(&self, a: &AtomicItem) -> Intrinsic {
        if let Some((pass, i)) = a.intrinsic.get()
            && pass == self.pass
        {
            return i;
        }
        let i = self.content_intrinsic(&a.node);
        a.intrinsic.set(Some((self.pass, i)));
        i
    }

    /// Outer min-/max-content contributions of an `inline-block`.
    fn atomic_outer(&self, a: &AtomicItem) -> Intrinsic {
        let style = &a.node.style;
        // `aspect-ratio` with a definite height gives the width (CSS Box Sizing 4 §7).
        match crate::aspect::atomic_width_from_height(style, 0.0, None) {
            Some(w) if !self.compressible(&a.node) => outer(style, || Intrinsic::new(w, w)),
            _ => self.outer_intrinsic(&a.node),
        }
    }

    /// Min-/max-content widths of the content box of an out-of-flow box (shrink-to-fit, CSS 2.1
    /// §10.3.7). Measured once per box, as it is laid out once.
    pub fn box_intrinsic(&self, b: &BoxNode) -> Intrinsic {
        self.content_intrinsic(b)
    }

    /// Min-/max-content widths of the content box of `b`. Memoized by the box's address: flex
    /// items and atomic inlines ask for theirs while their ancestors are measured and again while
    /// they are laid out, so without it a chain of nested `inline-flex` boxes measures its
    /// subtree once per ancestor (quadratic or worse in the nesting depth).
    #[inline(never)]
    pub(crate) fn content_intrinsic(&self, b: &BoxNode) -> Intrinsic {
        let key = std::ptr::from_ref(b) as usize;
        if !self.overridden(b)
            && let Some(i) = self.intrinsics.borrow().get(&key)
        {
            return *i;
        }
        let i = match self.kept_intrinsic(b) {
            KeptWidths::Found(i) => i,
            KeptWidths::No => self.content_intrinsic_uncached(b),
            KeptWidths::Open => {
                let i = self.content_intrinsic_uncached(b);
                if self.covers_heights(b) {
                    self.keep_intrinsic(i);
                } else {
                    self.skip_intrinsic();
                }
                i
            }
        };
        if !self.overridden(b) {
            self.intrinsics.borrow_mut().insert(key, i);
        }
        i
    }

    #[inline(never)]
    fn content_intrinsic_uncached(&self, b: &BoxNode) -> Intrinsic {
        let mut i = self.measure_intrinsic(b, true);
        if self.compressible(b) {
            i.min = 0.0;
        }
        i
    }

    /// Whether `b` is a replaced element with a percentage `width` or `max-width`, or a form
    /// field with a percentage `width`: it can be as narrow as its container, so it asks for no
    /// width of its own (CSS Box Sizing 3 §5.2.2). Buttons and the controls that look like one,
    /// check boxes and date fields do ask, as in other browsers.
    #[inline(never)]
    fn compressible(&self, b: &BoxNode) -> bool {
        let percent = |v: &lode_css::LengthPercentageAuto| {
            matches!(
                v,
                lode_css::LengthPercentageAuto::Percent(_)
                    | lode_css::LengthPercentageAuto::Calc(_)
            )
        };
        if b.replaced().is_some() {
            return percent(&b.style.width) || percent(&b.style.max_width);
        }
        percent(&b.style.width)
            && self.is_form_control(b)
            && self.html_element(b).is_some_and(|e| {
                let kind = e.attr("type").unwrap_or("").to_ascii_lowercase();
                let own_width = matches!(
                    kind.as_str(),
                    "button"
                        | "submit"
                        | "reset"
                        | "checkbox"
                        | "radio"
                        | "color"
                        | "date"
                        | "datetime-local"
                        | "month"
                        | "time"
                        | "week"
                );
                e.name != "button" && !(e.name == "input" && own_width)
            })
    }

    /// The outer contributions of `b` to the widths of its container ([`outer`]).
    pub(crate) fn outer_intrinsic(&self, b: &BoxNode) -> Intrinsic {
        let o = outer(&b.style, || self.content_intrinsic(b));
        if self.compressible(b) {
            return Intrinsic {
                min: Self::compressed_min(b).min(o.max),
                ..o
            };
        }
        o
    }

    /// The outer min-content contribution of a [`Self::compressible`] box. A `width` in pixels
    /// counts for nothing either beside a percentage `max-width`. Out of line, as the style it
    /// makes would be on the stack once per level of nested boxes.
    #[inline(never)]
    fn compressed_min(b: &BoxNode) -> f32 {
        let mut style = (*b.style).clone();
        style.width = lode_css::LengthPercentageAuto::Auto;
        if style.size_keywords.any() {
            style.size_keywords.width = lode_css::SizeKeyword::None;
        }
        outer(&style, || Intrinsic::new(0.0, 0.0)).min
    }

    #[inline(never)]
    pub(crate) fn measure_intrinsic(&self, b: &BoxNode, transfer_ratio: bool) -> Intrinsic {
        // Inline-size containment (`container-type: inline-size | size`, skipped contents, CSS
        // Containment 2 §3): the intrinsic inline size is that of a box without contents, which
        // is `contain-intrinsic-width` (CSS Sizing 4 §5.1) when it has a length, else 0.
        if crate::block::size_containment(&b.style).0 {
            let w = b.style.contain_intrinsic_width.length.map_or(0.0, finite);
            return Intrinsic::new(w, w);
        }
        // The non-breaking space keeping the editor line alive is not a
        // typed character. Reserve only the caret when there is no placeholder.
        if b.style.field_sizing == lode_css::FieldSizing::Content
            && let Some(n) = b.node
            && self
                .doc
                .element(n)
                .is_some_and(|e| matches!(e.name.as_str(), "input" | "textarea"))
            && lode_dom::forms::control_text(self.doc, n)
                .is_some_and(|ct| ct.placeholder && ct.text.is_empty())
        {
            return Intrinsic::new(1.0, 1.0);
        }
        if let Some(w) = (self.text_control_size(b).map(|(w, _)| w)).or_else(|| self.menu_width(b))
        {
            return Intrinsic::new(w, w);
        }
        let single = self.content_intrinsic_single(b, transfer_ratio);
        let st = &b.style;
        if !st.is_multicol()
            || st.display.is_table()
            || st.is_grid_layout()
            || matches!(st.display, Display::Flex | Display::InlineFlex)
        {
            return single;
        }
        Self::multicol_intrinsic(st, single)
    }

    /// The widths of a multicol container whose content measures `single` in one column. Out of
    /// line to keep the frames of the recursive measuring small.
    #[inline(never)]
    fn multicol_intrinsic(st: &ComputedStyle, single: Intrinsic) -> Intrinsic {
        // A multicol container: `column-count` columns of the content side by side with the
        // gaps (the used `column-gap`, `normal` being 1em); with only a `column-width` it is
        // at least one column wide. Approximate, like the other intrinsic widths here.
        let gap = match &st.column_gap {
            Gap::Normal => non_negative(finite(st.font_size)),
            g => gap_px(g),
        };
        match (st.column_count, st.column_width) {
            (Some(n), w) => {
                let n = n as f32;
                let add = (n - 1.0) * gap;
                let col = w.unwrap_or(0.0);
                Intrinsic::new(
                    non_negative(finite(n * single.min.max(col) + add)),
                    non_negative(finite(n * single.max.max(col) + add)),
                )
            }
            (None, Some(w)) => Intrinsic::new(single.min.max(w), single.max.max(w)),
            (None, None) => single,
        }
    }

    /// The max-content content width of `b` for MathML row layout: MathML rows do not break
    /// between their children (MathML Core §3.3.1.2). A non-MathML box uses its normal
    /// max-content width.
    pub(crate) fn preferred_content(&self, b: &BoxNode) -> f32 {
        if let Some(crate::box_gen::BoxExtra::Math(role)) = b.extra.as_deref() {
            return self.math_preferred(b, *role);
        }
        non_negative(finite(self.content_intrinsic(b).max))
    }

    /// The min-/max-content widths of the content box of a MathML element (`b`). Rows and
    /// tokens do not wrap, so the minimum equals the maximum: the sum of the children's outer
    /// preferred widths (`mspace` contributes its resolved `width`).
    fn math_preferred(&self, b: &BoxNode, role: crate::mathml::MathRole) -> f32 {
        use crate::mathml::MathRole;
        if role == MathRole::Space {
            return 0.0;
        }
        match &b.content {
            BoxContent::Blocks(children) => {
                let mut sum = 0.0f32;
                for c in children {
                    let w = outer(&c.style, || {
                        let c = self.preferred_content(c);
                        Intrinsic::new(c, c)
                    })
                    .max;
                    sum = finite(sum + w);
                }
                non_negative(sum)
            }
            BoxContent::Inline(items) => {
                non_negative(finite(self.inline_intrinsic(items, &b.abs, &b.style).max))
            }
        }
    }

    /// The used content width of a MathML box whose containing block is `cbw` wide: the CSS
    /// `width` (and limits, `box-sizing`), or the MathML preferred width when `auto`.
    pub(crate) fn math_used_width(&self, b: &BoxNode, cbw: f32) -> f32 {
        let style = &b.style;
        let edges = horizontal_edges(style, cbw);
        let margins = resolve_margin(&style.margin.left, cbw).unwrap_or(0.0)
            + resolve_margin(&style.margin.right, cbw).unwrap_or(0.0);
        let available = non_negative(cbw - margins - edges);
        let c = self.preferred_content(b);
        let content = Intrinsic::new(c, c);
        let sizes = width_sizes(
            style,
            Some(cbw),
            edges,
            Some(available),
            Some(content),
            margins,
        );
        let limits = (sizes.min.unwrap_or(0.0), sizes.max.unwrap_or(MAX_COORD));
        let width = sizes.width.unwrap_or(c);
        clamp_size(width, limits)
    }

    #[inline(never)]
    fn content_intrinsic_single(&self, b: &BoxNode, transfer_ratio: bool) -> Intrinsic {
        if let Some(crate::box_gen::BoxExtra::Math(role)) = b.extra.as_deref() {
            let w = self.math_preferred(b, *role);
            return Intrinsic::new(w, w);
        }
        // A replaced element's content width is its used width (percentages count as `auto`).
        if let Some(r) = b.replaced() {
            return self.replaced_intrinsic(b, r);
        }
        // `aspect-ratio` with a definite height gives the width, whatever the content measures
        // (CSS Box Sizing 4 §5.1).
        if transfer_ratio
            && let Some(w) = crate::aspect::atomic_width_from_height(&b.style, 0.0, None)
        {
            return Intrinsic::new(w, w);
        }
        match &b.content {
            BoxContent::Blocks(_) if b.style.display.is_table() => self.table_intrinsic(b),
            // A single-line flex container in a row is as wide as its items side by side (the
            // sum of their contributions, CSS Flexbox 1 §9.9.1 simplified: flex factors and
            // `flex-basis` are ignored); in a column it is as wide as its widest item.
            BoxContent::Blocks(children)
                if matches!(b.style.display, Display::Flex | Display::InlineFlex)
                    && matches!(
                        b.style.flex_direction,
                        FlexDirection::Row | FlexDirection::RowReverse
                    ) =>
            {
                self.flex_row_intrinsic(&b.style, children)
            }
            // A wrapping column container with a definite height is as wide as its lines side by
            // side (§9.9.1), when every item has a definite height.
            BoxContent::Blocks(children)
                if matches!(b.style.display, Display::Flex | Display::InlineFlex)
                    && b.style.flex_wrap != FlexWrap::NoWrap
                    && matches!(
                        b.style.flex_direction,
                        FlexDirection::Column | FlexDirection::ColumnReverse
                    )
                    && self
                        .flex_column_wrap_intrinsic(&b.style, children)
                        .is_some() =>
            {
                self.flex_column_wrap_intrinsic(&b.style, children)
                    .unwrap_or_default()
            }
            BoxContent::Blocks(children) if b.style.is_grid_layout() => {
                self.grid_intrinsic(b, children)
            }
            BoxContent::Blocks(children) => self.blocks_intrinsic(children),
            BoxContent::Inline(items) => self.inline_intrinsic(items, &b.abs, &b.style),
        }
    }

    /// The width of a replaced element. A percentage `height` counts when the containing block
    /// has a `height` in pixels, as for an icon that fills a box of 32px.
    #[inline(never)]
    fn replaced_intrinsic(&self, b: &BoxNode, r: &crate::replaced::ReplacedContent) -> Intrinsic {
        let style = &*b.style;
        let natural = r.natural(style);
        let around = if percent_height(b) {
            self.height_around(b)
        } else {
            Height::Unknown
        };
        let cbh = match around {
            Height::Px(h) => Some(h),
            _ => None,
        };
        let auto =
            |v: &lode_css::LengthPercentageAuto| matches!(v, lode_css::LengthPercentageAuto::Auto);
        // It has no width of its own, and takes what there is.
        let cbw = (natural.is_some_and(|n| n.fills)
            && auto(&style.width)
            && (auto(&style.height) || matches!(around, Height::Auto)))
        .then_some(0.0);
        let (w, _) = crate::replaced::used_size(style, natural, cbw, cbh);
        Intrinsic::new(w, w)
    }

    /// The height of the content box that contains the replaced element `b`, from the styles
    /// around it.
    #[inline(never)]
    fn height_around(&self, b: &BoxNode) -> Height {
        if matches!(
            b.style.position,
            lode_css::Position::Absolute | lode_css::Position::Fixed
        ) {
            return Height::Unknown;
        }
        // The containing blocks, up to the one that says how high it is.
        let mut chain: Vec<SharedStyle> = Vec::new();
        let mut at = b.node;
        let mut height = Height::Unknown;
        for _ in 0..crate::MAX_DEPTH {
            let Some(up) = at.and_then(|n| self.doc.flat_parent(n)) else {
                break;
            };
            let Some(style) = crate::zoom::shared(self.styles, up) else {
                break;
            };
            at = Some(up);
            if matches!(style.display, Display::Inline | Display::Contents) {
                continue;
            }
            height = own_height(&style, None);
            let next = matches!(height, Height::Percent)
                || (matches!(height, Height::Auto) && chain.len() < MAX_STRETCHED);
            chain.push(style);
            if !next {
                break;
            }
        }
        // In quirks mode the root element is as high as the window, and percentages go by what is
        // around boxes with an `auto` height.
        let quirks = self.doc.quirks_mode();
        if quirks
            && matches!(height, Height::Auto)
            && at == self.doc.document_element()
            && let Some(root) = chain.last()
        {
            height = Height::Px(non_negative(
                self.icb_height - crate::block::outer_edges(root),
            ));
        }
        let body = self.doc.body().filter(|_| quirks);
        let body = body.and_then(|b| crate::zoom::shared(self.styles, b));
        // The outermost one counts.
        let old = self.heights_from.get();
        if old.is_none() || !self.is_around(old, at) {
            self.heights_from.set(at);
        }
        while let Some(outer) = chain.pop()
            && let Some(inner) = chain.last()
        {
            height = match (own_height(inner, None), height) {
                (Height::Percent, Height::Px(h)) => own_height(inner, Some(h)),
                (Height::Percent, h) => h,
                (Height::Auto, Height::Px(h))
                    if quirks && crate::block::lets_percentages_out(inner) =>
                {
                    let at_body = body.as_ref().is_some_and(|b| SharedStyle::ptr_eq(b, inner));
                    let edges = if at_body {
                        crate::block::outer_edges(inner)
                    } else {
                        0.0
                    };
                    Height::Px(non_negative(h - edges))
                }
                (Height::Auto, Height::Px(h)) => stretched(inner, &outer, h),
                (h, _) => h,
            };
        }
        height
    }

    /// Whether the box `b` holds everything that the percentage heights in it were taken from.
    /// If not, its widths are of use in this place only.
    #[inline(never)]
    fn covers_heights(&self, b: &BoxNode) -> bool {
        let from = self.heights_from.get();
        if from.is_none() {
            return true;
        }
        let covers = self.is_around(b.node, from);
        if covers {
            self.heights_from.set(None);
        }
        covers
    }

    /// Whether `node` is `inner` or one of its ancestors.
    fn is_around(&self, node: Option<NodeId>, inner: Option<NodeId>) -> bool {
        let mut at = inner;
        for _ in 0..crate::MAX_DEPTH {
            if at.is_none() || at == node {
                break;
            }
            at = at.and_then(|n| self.doc.flat_parent(n));
        }
        at.is_some() && at == node
    }

    #[inline(never)]
    fn flex_row_intrinsic(&self, style: &ComputedStyle, children: &[BoxNode]) -> Intrinsic {
        let gap = gap_px(&style.column_gap);
        let wrap = style.flex_wrap != FlexWrap::NoWrap;
        let mut acc = Intrinsic::default();
        for (i, c) in children.iter().enumerate() {
            let o = self.outer_intrinsic(c);
            let g = if i == 0 { 0.0 } else { gap };
            // A wrapping container is as narrow as its widest item.
            let min = if wrap {
                acc.min.max(o.min)
            } else {
                acc.min + o.min + g
            };
            acc = Intrinsic::new(min, acc.max + o.max + g);
        }
        Intrinsic::new(non_negative(finite(acc.min)), non_negative(finite(acc.max)))
    }

    /// A `flex-flow: column wrap` container whose `height` is a length: its items (in `order`)
    /// are packed into lines of that height by their outer heights, and its max-content width
    /// is the sum of the lines' widest items plus the column gaps (CSS Flexbox 1 §9.9.1). An
    /// item's height is its `flex-basis` or `height` when that is a length; `None` (the plain
    /// widest-item rule applies) when the container's height or an item's is not one, or for a
    /// `wrap-reverse` order. The min-content width is the widest item's.
    #[inline(never)]
    fn flex_column_wrap_intrinsic(
        &self,
        style: &ComputedStyle,
        children: &[BoxNode],
    ) -> Option<Intrinsic> {
        let px = |v: lode_css::LengthPercentageAuto| match v {
            lode_css::LengthPercentageAuto::Px(p) => Some(non_negative(p)),
            _ => None,
        };
        let edges = |st: &ComputedStyle| {
            let m = resolve_margin(&st.margin.top, 0.0).unwrap_or(0.0)
                + resolve_margin(&st.margin.bottom, 0.0).unwrap_or(0.0);
            let pb = if st.box_sizing == lode_css::BoxSizing::BorderBox {
                0.0
            } else {
                crate::flex::vertical_edges(st, 0.0)
            };
            m + pb
        };
        let avail = px(style.height.clone())?;
        let avail = if style.box_sizing == lode_css::BoxSizing::BorderBox {
            non_negative(avail - crate::flex::vertical_edges(style, 0.0))
        } else {
            avail
        };
        let mut items: Vec<&BoxNode> = children.iter().collect();
        items.sort_by_key(|c| c.style.order);
        let (row_gap, col_gap) = (gap_px(&style.row_gap), gap_px(&style.column_gap));
        let (mut total, mut min) = (0.0f32, 0.0f32);
        let (mut used, mut line_w, mut count) = (0.0f32, 0.0f32, 0usize);
        for c in items {
            let st = &c.style;
            let main = match st.flex_basis {
                lode_css::FlexBasis::Size(lode_css::LengthPercentage::Px(p)) => non_negative(p),
                lode_css::FlexBasis::Auto => px(st.height.clone())?,
                _ => return None,
            };
            let h = finite(main + edges(st));
            let o = self.outer_intrinsic(c);
            min = min.max(o.min);
            let gap = if count == 0 { 0.0 } else { row_gap };
            if count > 0 && used + gap + h > avail {
                total = finite(total + line_w + col_gap);
                (used, line_w, count) = (0.0, 0.0, 0);
            }
            used = finite(used + if count == 0 { 0.0 } else { row_gap } + h);
            line_w = line_w.max(o.max);
            count += 1;
        }
        total = finite(total + line_w);
        Some(Intrinsic::new(min, total))
    }

    /// The widths of the block-level children (CSS 2.1 §10.3.5 leaves the preferred widths of a
    /// box with floats to the user agent; this follows the usual practice): an in-flow child
    /// contributes its widths; a float contributes its min-content width to the minimum, and
    /// floats that can sit side by side (a run of floats not separated by an in-flow block or a
    /// `clear`) add up in the maximum, since a wide enough container shows them on one row. A box
    /// that keeps off floats sits beside them too.
    #[inline(never)]
    fn blocks_intrinsic(&self, children: &[BoxNode]) -> Intrinsic {
        let mut acc = Intrinsic::default();
        // The max-content widths of the run of floats that share a row, on each side.
        let (mut left, mut right) = (0.0f32, 0.0f32);
        for c in children {
            let float = c.style.float != lode_css::Float::None;
            let avoids = crate::block::avoids_floats(c);
            if float || avoids {
                use lode_css::Clear;
                if matches!(
                    c.style.clear,
                    Clear::Left | Clear::InlineStart | Clear::Both
                ) {
                    left = 0.0;
                }
                if matches!(c.style.clear, Clear::Right | Clear::InlineEnd | Clear::Both) {
                    right = 0.0;
                }
            }
            let mut o = self.outer_intrinsic(c);
            if float {
                match crate::block::float_side(c.style.float, false) {
                    lode_css::Float::Right => right = finite(right + o.max),
                    _ => left = finite(left + o.max),
                }
                acc = acc.union(Intrinsic::new(o.min, finite(left + right)));
                continue;
            }
            if avoids {
                // Its margins overlap the floats.
                let margin = |m| crate::block::resolve_margin(m, 0.0).unwrap_or(0.0).max(0.0);
                let m = &c.style.margin;
                o.max = finite(o.max + (left - margin(&m.left)).max(0.0));
                o.max = finite(o.max + (right - margin(&m.right)).max(0.0));
            } else if c.kind == crate::BoxKind::AnonymousBlock {
                // Anonymous inline content can share a line with preceding floats. At
                // min-content it can move below them instead.
                o.max = finite(left + right + o.max);
            }
            (left, right) = (0.0, 0.0);
            acc = acc.union(o);
        }
        acc
    }

    /// Min-/max-content widths of an inline formatting context. Out of line so
    /// its locals stay off the recursive frames.
    #[inline(never)]
    fn inline_intrinsic(
        &self,
        items: &[InlineItem],
        abs: &[crate::box_gen::AbsChild],
        style: &ComputedStyle,
    ) -> Intrinsic {
        // The floats in the lines, by the item of their marker.
        let floats = if abs.iter().any(|a| crate::block::is_float(&a.node)) {
            self.line_float_widths(items, abs)
        } else {
            Vec::new()
        };
        let mut floats = LineFloats(&floats);
        let mut m = Measure {
            engine: self,
            items,
            fonts: vec![None; items.len()],
            space_widths: Vec::new(),
            features: None,
            open: Vec::new(),
        };
        let mut out = Intrinsic::default();
        // `text-indent` widens the lines it applies to (CSS Text 3 §9.1); a percentage cannot
        // be resolved here and counts 0.
        let indent = resolve_indent(&style.text_indent, 0.0);
        let (hanging, each_line) = (style.text_indent_hanging, style.text_indent_each_line);
        let mut first_para = true;
        let mut after_break = false;
        for p in &process_with_trim(items, self.doc, Styling::default(), style.white_space_trim) {
            // The line at the start of the paragraph: affected by the indent when it is the
            // first line of the block or, with `each-line`, follows a forced break; `hanging`
            // inverts the set.
            let base = if each_line {
                first_para || after_break
            } else {
                first_para
            };
            let para_indent = if base != hanging { indent } else { 0.0 };
            let mut line = para_indent;
            let mut first = true;
            // The last row of floats beside the line and the widest one, and the width of the line
            // without the white space at its end.
            let (mut row, mut rows, mut body) = (0.0f32, 0.0f32, line);
            let mut start = 0;
            let mut marks = p.marks.as_slice();
            for (end, mandatory) in break_cuts(self.text, p) {
                // A float shares the line with the text around it when there is room.
                floats.meet(&mut marks, end, body, (&mut row, &mut rows), &mut out);
                let s = m.segment(p, start, end, line);
                start = end;
                // A line broken at a soft hyphen ends in a hyphen: it widens the min-content
                // contribution of the segment (not the max-content one: no break there).
                let hyphen = if !mandatory && p.is_shy_cut(end) {
                    m.hyphen_width(p, end)
                } else {
                    0.0
                };
                // A segment after the first line of its paragraph is not the first line after
                // a forced break; `hanging` still inverts whether it is indented.
                let line_base = first && base;
                let seg_indent = if line_base != hanging { indent } else { 0.0 };
                let min = finite(seg_indent + s.body_min + hyphen);
                // A segment of hanging spaces only extends no line: its width is not counted.
                if s.body_max > 0.0 || s.full_max <= 0.0 {
                    body = finite(line + s.body_max);
                    out = out.union(Intrinsic::new(min, finite(body + rows)));
                }
                first = false;
                line = finite(line + s.full_max);
                if mandatory {
                    (line, row, rows, body) = (0.0, 0.0, 0.0, 0.0);
                }
            }
            floats.meet(
                &mut marks,
                usize::MAX,
                body,
                (&mut row, &mut rows),
                &mut out,
            );
            after_break = p.forced_end && !p.soft_end;
            first_para = false;
        }
        floats.rest(out)
    }

    /// The floats among `abs`, by the index of their marker in `items`.
    #[inline(never)]
    fn line_float_widths(
        &self,
        items: &[InlineItem],
        abs: &[crate::box_gen::AbsChild],
    ) -> Vec<LineFloatWidths> {
        use lode_css::{Clear, Float};
        let marker = |i: &InlineItem| match i {
            InlineItem::Open(o) => o.abs,
            _ => None,
        };
        let mut before = None;
        (items.iter().enumerate())
            .filter_map(|(item, i)| {
                let node = &abs.get(marker(i)?)?.node;
                if !crate::block::is_float(node) {
                    return None;
                }
                let side = crate::block::float_side(node.style.float, false);
                let below = match node.style.clear {
                    Clear::None => false,
                    Clear::Left | Clear::InlineStart => before == Some(Float::Left),
                    Clear::Right | Clear::InlineEnd => before == Some(Float::Right),
                    Clear::Both => before.is_some(),
                };
                before = Some(side);
                Some(LineFloatWidths {
                    item,
                    below,
                    widths: self.outer_intrinsic(node),
                })
            })
            .collect()
    }
}

/// A float in the lines of a block.
struct LineFloatWidths {
    /// The item of its marker.
    item: usize,
    /// It clears the float before it, so it starts a row of its own.
    below: bool,
    /// Its outer widths.
    widths: Intrinsic,
}

impl LineFloatWidths {
    /// The width of the row of floats `row` with this one.
    fn beside(&self, row: f32) -> f32 {
        finite(if self.below { 0.0 } else { row } + self.widths.max)
    }
}

/// The floats that no line has met yet.
struct LineFloats<'a>(&'a [LineFloatWidths]);

impl LineFloats<'_> {
    /// Takes the floats whose markers are among `marks` before the offset `end`: they are beside a
    /// line that is `body` wide. `row` is the last row of floats and the widest one.
    #[inline(never)]
    fn meet(
        &mut self,
        marks: &mut &[Mark],
        end: usize,
        body: f32,
        (row, rows): (&mut f32, &mut f32),
        out: &mut Intrinsic,
    ) {
        while let Some((f, rest)) = self.0.split_first()
            && let Some((m, after)) = marks.split_first()
            && m.offset < end
        {
            *marks = after;
            if f.item == m.item {
                self.0 = rest;
                *row = f.beside(*row);
                *rows = rows.max(*row);
                *out = out.union(Intrinsic::new(f.widths.min, finite(body + *rows)));
            }
        }
    }

    /// `out` with the floats that are left, in rows of their own.
    #[inline(never)]
    fn rest(self, mut out: Intrinsic) -> Intrinsic {
        let mut row = 0.0;
        for f in self.0 {
            row = f.beside(row);
            out = out.union(Intrinsic::new(f.widths.min, row));
        }
        out
    }
}

/// Widths of one segment (text between two cuts).
struct SegmentWidths {
    /// Without trailing collapsible spaces, atomics at their min-content width.
    body_min: f32,
    /// Without trailing collapsible spaces, atomics at their max-content width.
    body_max: f32,
    /// With trailing spaces, atomics at their max-content width.
    full_max: f32,
}

impl SegmentWidths {
    fn add(&mut self, min: f32, max: f32, hang: bool) {
        if !hang {
            self.body_min = finite(self.body_min + min);
            self.body_max = finite(self.body_max + max);
        }
        self.full_max = finite(self.full_max + max);
    }
}

struct Measure<'a, 'b, T> {
    engine: &'a BlockLayout<'b, T>,
    items: &'a [InlineItem],
    fonts: Vec<Option<(FontId, f32)>>,
    /// The width of a lone space by `item * 2 + small capitals`, measured once per item (empty
    /// until the first; see [`Measure::text_widths`]).
    space_widths: Vec<Option<f32>>,
    /// The OpenType features of the last item whose text was measured.
    features: Option<(usize, crate::inline::FeatureList)>,
    /// `Open` items whose `Close` has not been measured yet.
    open: Vec<usize>,
}

impl<T: TextSystem> Measure<'_, '_, T> {
    /// Width of the start (`open`) or end edge of the inline element for item `item`, and
    /// whether it lets the text on both sides kern.
    fn edge(&mut self, item: usize, open: bool) -> (f32, bool) {
        let of = if open {
            self.open.push(item);
            item
        } else {
            match self.open.pop() {
                Some(i) => i,
                None => return (0.0, true),
            }
        };
        match self.items.get(of) {
            Some(InlineItem::Open(o)) => {
                let (start, end) = edge_widths(&o.style, 0.0, false);
                let width = if open { start } else { end };
                let level = o.style.vertical_align == lode_css::VerticalAlign::Baseline;
                (width, width == 0.0 && level)
            }
            _ => (0.0, true),
        }
    }

    fn font(&mut self, item: usize, style: &ComputedStyle) -> (FontId, f32) {
        if let Some(Some(f)) = self.fonts.get(item) {
            return *f;
        }
        let font = select_font(self.engine.text, style);
        let f = (font, used_font_size(self.engine.text, font, style));
        if let Some(slot) = self.fonts.get_mut(item) {
            *slot = Some(f);
        }
        f
    }

    /// Width of the hyphen shown when a line breaks at the soft hyphen at `offset`.
    fn hyphen_width(&mut self, p: &Paragraph, offset: usize) -> f32 {
        let Some(item) = p.run_at(offset - 1).map(|r| r.item) else {
            return 0.0;
        };
        let Some(InlineItem::Text { style, .. }) = self.items.get(item) else {
            return 0.0;
        };
        let (font, size) = self.font(item, style);
        let spacing = (style.letter_spacing, style.word_spacing);
        finite(
            hyphen_run(
                self.engine.text,
                font,
                size,
                spacing,
                &style.font_features(),
            )
            .1
            .width,
        )
    }

    /// The `(min, max)` widths of `run` between `lo` and `hi`, starting at `at` on the line: an
    /// atomic's outer contributions (this is the recursion into nested boxes) or the text's.
    #[inline(never)]
    fn run_widths(
        &mut self,
        p: &Paragraph,
        run: &Run,
        (lo, hi): (usize, usize),
        at: f32,
    ) -> (f32, f32) {
        match self.items.get(run.item) {
            Some(InlineItem::Atomic(a)) => {
                let o = self.engine.atomic_outer(a);
                (o.min, o.max)
            }
            Some(InlineItem::Text { .. }) => self.text_widths(p, run, (lo, hi), at),
            _ => (0.0, 0.0),
        }
    }

    /// The `(min, max)` widths of the text of `run` between `lo` and `hi`, starting at `at` on
    /// the line. Out of line: its temporaries would enlarge the frame of `segment`, which is on
    /// the stack once per nesting level.
    #[inline(never)]
    fn text_widths(
        &mut self,
        p: &Paragraph,
        run: &Run,
        (lo, hi): (usize, usize),
        at: f32,
    ) -> (f32, f32) {
        let Some(InlineItem::Text { style, .. }) = self.items.get(run.item) else {
            return (0.0, 0.0);
        };
        let (font, mut size) = self.font(run.item, style);
        if run.small {
            size *= SMALL_CAPS_SCALE;
        }
        // A lone space (most often the one after a word) measures the same wherever it is.
        let space =
            (p.text.get(lo..hi) == Some(" ")).then(|| run.item * 2 + usize::from(run.small));
        if space.is_some() && self.space_widths.is_empty() {
            self.space_widths.resize(self.items.len() * 2, None);
        }
        let known = space.and_then(|k| self.space_widths.get(k).copied().flatten());
        let features = match self.features.take() {
            Some((item, features)) if item == run.item => features,
            _ => style.font_features(),
        };
        let width = match (known, p.text.get(lo..hi)) {
            (Some(w), _) => w,
            (None, Some(slice)) => {
                let spacing = (style.letter_spacing, style.word_spacing);
                // Tabs depend on where they fall on the line.
                tabbed_width(
                    self.engine.text,
                    self.engine.cache,
                    (font, size),
                    spacing,
                    style.tab_size,
                    slice,
                    at,
                    &features,
                    emoji_variant(style),
                )
            }
            (None, None) => 0.0,
        };
        if let Some(slot) = space.and_then(|k| self.space_widths.get_mut(k)) {
            *slot = Some(width);
        }
        // `overflow-wrap: anywhere` (and `word-break: break-word`) add soft wrap
        // opportunities between clusters, so the run's min-content contribution
        // is its widest cluster; `break-word` does not count (CSS Text 3 §5.5).
        let min = if run.wrap
            && (run.overflow_wrap == OverflowWrap::Anywhere
                || run.line_break == LineBreak::Anywhere)
        {
            let info = |_| {
                (
                    font,
                    size,
                    (style.letter_spacing, style.word_spacing),
                    None,
                    features.clone(),
                    emoji_variant(style),
                )
            };
            cluster_widths(self.engine.text, p, lo..hi, info)
                .iter()
                .fold(0.0f32, |m, c| m.max(c.1))
        } else {
            width
        };
        self.features = Some((run.item, features));
        (min, width)
    }

    /// Mirrors `InlineContext::kern_seams`: the kerning at `at`, where the text of `b` follows
    /// that of `a`.
    #[inline(never)]
    fn seam(&mut self, p: &Paragraph, a: &Run, b: &Run, at: usize) -> f32 {
        let (Some(InlineItem::Text { style: one, .. }), Some(InlineItem::Text { style: two, .. })) =
            (self.items.get(a.item), self.items.get(b.item))
        else {
            return 0.0;
        };
        let (font, size) = self.font(b.item, two);
        let (features, emoji) = (two.font_features(), emoji_variant(two));
        if a.small != b.small
            || self.font(a.item, one) != (font, size)
            || one.font_features() != features
            || emoji_variant(one) != emoji
            || (one.letter_spacing, one.word_spacing) != (two.letter_spacing, two.word_spacing)
        {
            return 0.0;
        }
        let size = if b.small {
            size * SMALL_CAPS_SCALE
        } else {
            size
        };
        let Some(texts) = p.text.split_at_checked(at) else {
            return 0.0;
        };
        seam_kern(self.engine.text, (font, size), &features, emoji, texts)
    }

    /// Mirrors `InlineContext::shape_segment`: the body (up to the trailing
    /// collapsible spaces) and the hanging spaces, each measured per run.
    fn segment(&mut self, p: &Paragraph, start: usize, end: usize, origin: f32) -> SegmentWidths {
        let body_end = p.hang_start(start, end);
        let mut w = SegmentWidths {
            body_min: 0.0,
            body_max: 0.0,
            full_max: 0.0,
        };
        let marks = marks_of(p, start, end);
        let mut next_mark = 0;
        // The run before in this segment, when nothing is between it and the next.
        let mut before: Option<&Run> = None;
        for (lo_part, hi_part, hang) in [(start, body_end, false), (body_end, end, true)] {
            if lo_part >= hi_part {
                continue;
            }
            let first = p.runs.partition_point(|r| r.range.end <= lo_part);
            for run in p.runs[first..]
                .iter()
                .take_while(|r| r.range.start < hi_part)
            {
                let lo = lo_part.max(run.range.start);
                let hi = hi_part.min(run.range.end);
                if lo >= hi {
                    continue;
                }
                if !self.edges_to(lo, &marks, &mut next_mark, &mut w) {
                    before = None;
                }
                if let Some(a) = before.replace(run)
                    && !hang
                    && a.item != run.item
                {
                    let kern = self.seam(p, a, run, lo);
                    w.add(kern, kern, false);
                }
                let (min, max) = self.run_widths(p, run, (lo, hi), finite(origin + w.full_max));
                w.add(min, max, hang);
            }
        }
        self.edges_to(usize::MAX, &marks, &mut next_mark, &mut w);
        w
    }

    /// Adds the edges from `next` on that are at `to` or before it. Whether the text on both sides
    /// of them is joined. Out of line, as `marks_of`: the frame of [`Self::segment`] is there for
    /// every level of nested inline boxes.
    #[inline(never)]
    fn edges_to(
        &mut self,
        to: usize,
        marks: &[(usize, usize, bool)],
        next: &mut usize,
        w: &mut SegmentWidths,
    ) -> bool {
        let mut joined = true;
        while let Some(&(offset, item, open)) = marks.get(*next)
            && offset <= to
        {
            let (e, joins) = self.edge(item, open);
            w.add(e, e, false);
            *next += 1;
            joined &= joins;
        }
        joined
    }
}

/// The offset, the item and the side of every edge of an inline element in a segment.
#[inline(never)]
fn marks_of(p: &Paragraph, start: usize, end: usize) -> Vec<(usize, usize, bool)> {
    p.segment_marks(start, end)
        .map(|m| (m.offset, m.item, m.open))
        .collect()
}
