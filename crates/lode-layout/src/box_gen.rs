//! Box generation: turns the styled DOM into a tree of block-level boxes, each
//! holding either block children or a flat list of inline items.
//!
//! - Elements without a computed style, and `display: none` elements, generate
//!   nothing (with their subtree). Comments, doctypes and other non-element,
//!   non-text nodes are ignored.
//! - `block` and `list-item` generate a block box; a `list-item` also carries its
//!   marker (see [`crate::list`]). The root element always generates a block box
//!   (it is blockified).
//! - Inline elements are flattened (their `opacity` is multiplied into the text items they
//!   contain): their text becomes inline items styled by the nearest element. An inline element
//!   that has a background, a border, horizontal padding or a horizontal margin is also bracketed
//!   by [`InlineItem::Open`] / [`InlineItem::Close`] markers (always balanced), which carry its
//!   style so that inline layout can reserve its start and end edges and emit one painted
//!   fragment per line (see [`crate::inline`]). Other inline elements emit no markers.
//! - `<br>` (with `display: inline`) becomes a forced line break.
//! - A flex container (`flex`, `inline-flex`; see [`crate::flex`]) generates a box whose content
//!   is the list of its flex items: each element child (blockified), and one anonymous block per
//!   contiguous run of text. `inline-flex` is atomic like `inline-block`. A grid container
//!   (`grid`, `inline-grid`; see [`crate::grid`]) generates its grid items exactly the same way.
//!   A `grid-lanes` container (`grid-lanes`, `inline-grid-lanes`; CSS Grid 3) generates a block
//!   container for now: its lanes are not implemented, so `grid-lanes` lays out like `block` and
//!   `inline-grid-lanes` like `inline-block`.
//! - Tables (CSS 2.1 §17.2.1): `table`, `inline-table`, the row groups, rows and cells generate boxes
//!   whose children are fixed up while the tree is built ([`fix_children`]): children that are
//!   not proper for their parent (a cell directly in a table, text in a row, ...) are wrapped
//!   in anonymous cell / row / row-group boxes (stage 2), and table-internal boxes whose parent
//!   is not a table are wrapped in an anonymous table (stage 3, in [`group`]); whitespace-only
//!   runs between proper children generate nothing. A table's content is its captions first, then
//!   the first `table-header-group`, the other groups in tree order, and the first
//!   `table-footer-group` last. `table-column(-group)` elements generate content-less boxes that
//!   only carry style for the table (see [`crate::table_grid::ColDef`]); outside a table they
//!   generate nothing.
//! - `inline-block` generates a block container (kind
//!   [`BoxKind::InlineBlock`]) that sits in the inline item list as one atomic
//!   item; its own contents are grouped like any block container's.
//! - Block-in-inline: a block nested in an inline element is hoisted to the
//!   enclosing block container, splitting the inline run around it. The element's markers then
//!   land in different inline runs: a `Close` without its `Open` is ignored and an `Open` without
//!   its `Close` ends with its run (the element is not re-opened after the block). The hoisted
//!   block is still inside the inline elements' `opacity` (multiplied into its own style, so it
//!   paints as one group) and, when the outermost of them is `position: relative`, takes its
//!   `position` and `z-index`, so that it paints in that element's layer (its `inset` already
//!   moves it, see [`BoxNode::inline_relative`]).
//! - A container with both block and inline children wraps each inline run in
//!   an anonymous block; runs that are only collapsible white space generate none.
//! - Generated content: an element's `::before` / `::after` style (see
//!   [`StyledDocument::pseudo`]) becomes the first / last child of its box, as an inline run
//!   (text, bracketed like an inline element when it paints a box), an `inline-block` atomic
//!   item or a block box, by its `display`. The DOM is untouched: generated text items carry
//!   their string and the originating element as their node. The box of a block pseudo-element
//!   has no node.
//! - `<details>` (HTML §15.5.4): the first `summary` child is the summary slot; the other
//!   children become the children of a generated box styled by `::details-content` (a block
//!   container by default, hidden while closed by `content-visibility: hidden` in the UA
//!   sheet), with the element's `::before` / `::after` outside both slots.
//! - `::first-letter`: see [`crate::first_letter`]; `::first-line`: see [`crate::first_line`].
//! - Element nesting deeper than [`MAX_DEPTH`] is not descended into, which keeps
//!   the recursive passes within a small, fixed stack budget.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use lode_css::{
    BorderCollapse, ComputedStyle, Display, LengthPercentage, LengthPercentageAuto,
    ListStylePosition, Position, PseudoElement, RubyAlign, RubyPosition, SharedStyle,
    StyledDocument, TextAlign, VerticalAlign, WhiteSpaceCollapse,
};
use lode_dom::{Document, NodeData, NodeId};

use crate::BoxKind;
use crate::counters::Counters;
use crate::list::{BulletShape, MarkerSpec, list_info, marker_spec};
use crate::replaced::{ControlMark, ImageMap, ReplacedContent};
use crate::table_grid::{MAX_TABLE_COLUMNS, collapse_table};
use crate::whitespace::is_collapsible_ws;

/// Maximum element nesting depth that generates boxes; deeper content is dropped.
pub const MAX_DEPTH: usize = 256;

/// A block-level box before layout.
#[derive(Debug)]
pub(crate) struct BoxNode {
    pub kind: BoxKind,
    pub node: Option<NodeId>,
    /// The tree-order key of the box (see [`crate::LayoutBox::order`]); 0 for anonymous boxes.
    pub order: crate::BoxOrder,
    /// Boxed: `ComputedStyle` is large (inline `calc()` data), and box generation recurses
    /// up to [`MAX_DEPTH`] levels, so values moved through those frames must stay small.
    pub style: SharedStyle,
    pub content: BoxContent,
    /// The outside list marker of a `list-item` or the resolved borders of a collapsed table.
    /// One boxed field for both: `BoxNode` is moved through the recursive frames of box
    /// generation, so it stays small.
    pub extra: Option<Box<BoxExtra>>,
    /// Out-of-flow (`position: absolute | fixed`) child boxes, in tree order. They take no part
    /// in `content`, so normal flow and intrinsic sizing never see them.
    pub abs: Vec<AbsChild>,
    /// The `inset` of every open `position: relative` inline element this block was hoisted
    /// out of (block-in-inline), innermost first. Layout moves the block by their cumulative
    /// offset, so a block inside a relative inline element moves with it (CSS 2.1 §9.4.3, WPT
    /// `position-relative-001`). `None` for every other box.
    pub inline_relative: Option<Box<[lode_css::Edges<lode_css::LengthPercentageAuto>]>>,
    /// `::first-line` (see [`crate::first_line`]): set on the block whose inline content holds the
    /// first line of a block with `::first-line` rules.
    pub first_line: Option<Box<FirstLine>>,
}

/// The first-line style of the block that holds the first line (see [`BoxNode::first_line`]).
#[derive(Debug)]
pub(crate) struct FirstLine {
    /// The element whose `::first-line` applies (the box's element, or the one an anonymous box
    /// is inside).
    pub node: NodeId,
    /// Its first-line style ([`StyledDocument::first_line`]): the first line's strut and background.
    pub style: ComputedStyle,
}

/// What only some boxes have (see [`BoxNode::extra`]).
#[derive(Debug)]
pub(crate) enum BoxExtra {
    /// The marker of a `list-item`, with the style of its `::marker` when a rule matched it
    /// (the item's own style otherwise).
    Marker(MarkerSpec, Option<SharedStyle>),
    /// The resolved borders of a `border-collapse: collapse` table (see [`crate::table_grid`]).
    Collapsed(crate::table_grid::CollapsedBorders),
    /// An `<img>`: the box is replaced content with no children (see [`crate::replaced`]).
    Replaced(ReplacedContent),
    /// A mark painted over a box that lays out normally (the arrow of a `select`).
    Decor(ControlMark),
    /// A horizontal box inside a vertical subtree (see [`crate::vertical`]): laid out in the
    /// horizontal axes and placed into the transposed flow by its physical size and margins.
    Orthogonal,
    /// A generated ruby segment: the index of its annotation child and the alignment to apply
    /// to it after layout (`ruby-align`).
    Ruby { annotation: usize, align: RubyAlign },
}

impl BoxNode {
    /// The replaced content of an `<img>` box.
    pub(crate) fn replaced(&self) -> Option<&ReplacedContent> {
        match self.extra.as_deref() {
            Some(BoxExtra::Replaced(r)) => Some(r),
            _ => None,
        }
    }

    /// What the painter gets as [`crate::LayoutBox::replaced`]: the replaced content, or the
    /// mark of a box that only decorates itself.
    pub(crate) fn paint_content(&self) -> Option<ReplacedContent> {
        match self.extra.as_deref() {
            Some(BoxExtra::Replaced(r)) => Some(r.clone()),
            Some(BoxExtra::Decor(m)) => Some(ReplacedContent {
                image: None,
                canvas_size: None,
                control: Some(*m),
                density: 1.0,
                svg: None,
            }),
            _ => None,
        }
    }
}

/// An out-of-flow box and where it would have been in flow (its static position).
#[derive(Debug)]
pub(crate) struct AbsChild {
    /// For block content: the number of in-flow child blocks before the box (the static
    /// position is where the next block would start). For inline content: 0 before any inline
    /// item, 1 after some (the static position is then below the lines).
    pub anchor: usize,
    pub node: BoxNode,
}

#[derive(Debug)]
pub(crate) enum BoxContent {
    Blocks(Vec<BoxNode>),
    Inline(Vec<InlineItem>),
}

/// One item of an inline formatting context.
#[derive(Debug)]
pub(crate) enum InlineItem {
    /// A text node; `style` carries the inherited properties of its nearest element (including
    /// the propagated text decorations) and, as `opacity`, the product of the opacities of the
    /// inline elements between the text and its block container.
    Text {
        node: NodeId,
        style: SharedStyle,
        /// The text of generated content (`::before` / `::after`); `node` is then the
        /// originating element. `None`: the text of the DOM text node `node`.
        generated: Option<Arc<str>>,
        /// The style the text has on the first line of a block with `::first-line` rules (the
        /// same shape as `style`); `None` when the text is not in a first-line context.
        first_line: Option<SharedStyle>,
        /// The generated row of a selected option in a list box (painted with the selection
        /// highlight behind it); `false` for all other text.
        option_selected: bool,
    },
    /// The start of an inline element with its own box (background, border, padding or margin).
    Open(Box<OpenItem>),
    /// The end of the innermost open inline element.
    Close,
    /// A forced line break (`<br>`) and the floats that what follows it clears.
    LineBreak(lode_css::Clear),
    /// An atomic inline-level box (`inline-block`).
    Atomic(Box<AtomicItem>),
}

/// An inline element whose own box is represented in the inline item list.
#[derive(Debug)]
pub(crate) struct OpenItem {
    pub node: NodeId,
    /// The element's own computed style (font, padding, border, margin, background).
    pub style: SharedStyle,
    /// Product of the opacities of the element and the inline elements around it.
    pub alpha: f32,
    /// The element's style on the first line of a block with `::first-line` rules.
    pub first_line: Option<SharedStyle>,
    /// For the zero-width marker of an out-of-flow box: its index in the `abs` list of the box
    /// whose inline content this is (the marker records where the box would have been, see
    /// [`crate::inline`]). `None` for an element.
    pub abs: Option<usize>,
}

/// One ruby base or annotation collected from a ruby container's children before the segments
/// are paired into atomic boxes.
struct RubyPart {
    node: Option<NodeId>,
    order: crate::BoxOrder,
    style: SharedStyle,
    children: Vec<Child>,
}

/// An `inline-block` in an inline item list.
#[derive(Debug)]
pub(crate) struct AtomicItem {
    /// The box; its contents form a block formatting context.
    pub node: BoxNode,
    /// Soft wraps before and after the box are allowed (the surrounding
    /// inline content has `white-space: normal`).
    pub wrap: bool,
    /// Memoized min-/max-content widths of the box's content box, so that
    /// intrinsic sizing visits every box once however deeply they nest.
    pub intrinsic: Cell<Option<crate::intrinsic::Intrinsic>>,
}

enum Child {
    Inline(InlineItem),
    Block(BoxNode),
    /// A table-internal box (caption, row group, row or cell) that is not yet known to have a
    /// proper parent; the flag says its parent element is an inline box (`display: inline`).
    Table(BoxNode, bool),
    /// An out-of-flow box (`position: absolute | fixed`).
    Abs(BoxNode),
}

pub(crate) fn is_out_of_flow(s: &ComputedStyle) -> bool {
    matches!(s.position, Position::Absolute | Position::Fixed)
}

/// What `canvas` shows now.
pub(crate) fn canvas_image(
    canvas: &lode_dom::canvas::Canvas,
) -> Option<Arc<lode_image::DecodedImage>> {
    lode_image::DecodedImage::from_premultiplied(canvas.width, canvas.height, canvas.pixels.clone())
        .map(Arc::new)
}

/// Builds the box of the root element, or `None` when it generates no box.
///
/// `blocks` is the block cache of the previous pass, if any: the text items of the blocks it holds
/// share their styles with it. `kept` holds the plain blocks of the previous box tree, if
/// any: those that would be generated again unchanged are taken from it (see
/// [`crate::box_reuse`]).
pub(crate) fn build_root(
    doc: &Document,
    styles: &StyledDocument,
    images: &ImageMap,
    blocks: Option<&RefCell<crate::block_cache::Store>>,
    kept: Option<&RefCell<crate::box_reuse::Store>>,
) -> Option<(BoxNode, Vec<BoxNode>)> {
    let root = doc.document_element()?;
    let style = crate::zoom::shared(styles, root)?;
    if style.display == Display::None {
        return None;
    }
    let mut with_canvases = None;
    for (id, canvas) in doc.canvases() {
        if doc.is_flat_inclusive_ancestor(root, id)
            && let Some(image) = canvas_image(canvas)
        {
            with_canvases
                .get_or_insert_with(|| images.clone())
                .insert(id, image.into());
        }
    }
    let images = with_canvases.as_ref().unwrap_or(images);
    let builder = Builder {
        doc,
        styles,
        images,
        counters: RefCell::new(Counters::with_styles(styles.counter_styles().clone())),
        orders: tree_order_keys(doc, styles, root),
        blocks,
        kept,
        spare: RefCell::new(Vec::new()),
        use_budget: Cell::new(MAX_USE_EXPANSIONS),
        checks_left: Cell::new(crate::box_reuse::MAX_CHECKS),
        kept_root: Cell::new(None),
        render_state: Cell::new(None),
        saved_counters: RefCell::new(None),
        root_frame: Cell::new(false),
        ids: OnceCell::new(),
    };
    builder.enter(root, &style);
    let base = builder.block(root, &style, 1);
    // Detached formatting contexts are claimed against the viewport, outside
    // ancestor transform, clipping and stacking contexts.
    let mut layers = Vec::new();
    for &(id, _) in doc.top_layer() {
        let Some(s) = crate::zoom::shared(styles, id).filter(|s| s.display != Display::None) else {
            continue;
        };
        if let Some(mut ps) = crate::zoom::pseudo(styles, id, lode_css::PseudoElement::Backdrop)
            .filter(|s| s.display != Display::None)
        {
            ps.position = lode_css::Position::Fixed;
            ps.z_index = Some(i32::MAX);
            layers.push(BoxNode {
                node: None,
                order: crate::BoxOrder {
                    key: u32::MAX - 64 + layers.len() as u32,
                    pseudo: Some(id),
                },
                style: ps,
                kind: BoxKind::Block,
                content: BoxContent::Blocks(vec![]),
                extra: None,
                abs: vec![],
                inline_relative: None,
                first_line: None,
            });
        }
        let mut s = s.clone();
        s.position = lode_css::Position::Fixed;
        s.z_index = Some(i32::MAX);
        if matches!(s.display, Display::Inline | Display::InlineBlock) {
            s.display = Display::Block
        }
        builder.enter(id, &s);
        let mut b = builder.block(id, &s, 1);
        b.order = (u32::MAX - 64 + layers.len() as u32).into();
        layers.push(b);
    }
    Some((base, layers))
}

/// The tree-order keys of the elements below `root`, indexed by node slot: `[box, ::before,
/// ::after]`. A walk numbers an element when it is entered, then its `::before`, then (after all
/// its descendants) its `::after`, so comparing keys compares positions in the document's tree
/// order, which is the order CSS 2.1 Appendix E paints positioned boxes in. Keys start at 1 (0
/// means no key). Iterative; one pass over the tree. Slots that are not reached have no keys, and
/// neither have elements with `display: none` and what is in them: boxes keep their keys when a
/// `<script>` comes or goes.
pub(crate) fn tree_order_keys(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    root: NodeId,
) -> Vec<[u32; 3]> {
    let mut keys = vec![[0u32; 3]; doc.len()];
    let mut next = 1u32;
    // (element, its children not yet visited)
    let mut stack = vec![(root, doc.flat_children(root))];
    if let Some(k) = keys.get_mut(root.index()) {
        *k = [next, next + 1, 0];
        next += 2;
    }
    while let Some((el, children)) = stack.last_mut() {
        let el = *el;
        match children.next() {
            Some(c) => {
                let hidden = || styles.get(c).is_some_and(|s| s.display == Display::None);
                if doc.element(c).is_some() && !hidden() {
                    if let Some(k) = keys.get_mut(c.index()) {
                        *k = [next, next + 1, 0];
                        next = next.saturating_add(2);
                    }
                    stack.push((c, doc.flat_children(c)));
                }
            }
            None => {
                if let Some(k) = keys.get_mut(el.index()) {
                    k[2] = next;
                    next = next.saturating_add(1);
                }
                stack.pop();
            }
        }
    }
    keys
}

/// Calls `f` on `root` and every box below it (also the atomic inline boxes and the out-of-flow
/// boxes). Iterative.
fn for_each_box_mut(root: &mut BoxNode, f: &mut dyn FnMut(&mut BoxNode)) {
    let mut stack = vec![root];
    while let Some(b) = stack.pop() {
        f(b);
        match &mut b.content {
            BoxContent::Blocks(v) => stack.extend(v.iter_mut()),
            BoxContent::Inline(v) => stack.extend(v.iter_mut().filter_map(|i| match i {
                InlineItem::Atomic(a) => Some(&mut a.node),
                _ => None,
            })),
        }
        stack.extend(b.abs.iter_mut().map(|a| &mut a.node));
    }
}

/// Puts the items of a flex or grid container in their `order` (a stable sort; layout sorts the
/// same way) and renumbers their tree-order keys so that the keys follow the order-modified
/// document order, which is the order the items and what is positioned inside them paint in
/// (CSS Flexbox 1 §5.4, Grid 1 §8.3). Each item's keys (the item and all below it) move as a block
/// to where the item now is; the block lengths are kept. Nothing changes when the `order` values
/// do not reorder the items.
fn reorder_items(items: &mut [BoxNode]) {
    if items
        .windows(2)
        .all(|w| w[0].style.order <= w[1].style.order)
    {
        return;
    }
    items.sort_by_key(|b| b.style.order);
    // The key range of each item's subtree (`None` for anonymous items, which have no keys).
    let ranges: Vec<Option<(u32, u32)>> = items
        .iter_mut()
        .map(|b| {
            let mut range: Option<(u32, u32)> = None;
            for_each_box_mut(b, &mut |n| {
                let key = n.order.key;
                if key != 0 {
                    range = Some(range.map_or((key, key), |(lo, hi)| (lo.min(key), hi.max(key))));
                }
            });
            range
        })
        .collect();
    // The first key of the container's items (in document order): the new blocks start there.
    let Some(start) = ranges.iter().flatten().map(|r| r.0).min() else {
        return;
    };
    let mut next = i64::from(start);
    for (b, range) in items.iter_mut().zip(ranges) {
        let Some((lo, hi)) = range else { continue };
        let delta = next - i64::from(lo);
        next += i64::from(hi - lo) + 1;
        for_each_box_mut(b, &mut |n| {
            let key = &mut n.order.key;
            if *key != 0 {
                *key = u32::try_from(i64::from(*key) + delta).unwrap_or(*key);
            }
        });
    }
}

/// Most child slots a container reserves before collecting its children (see
/// [`Builder::container`]); more grow the vector as usual.
const RESERVED_CHILDREN: usize = 256;

struct Builder<'a> {
    doc: &'a Document,
    styles: &'a StyledDocument,
    /// The decoded images of `<img>` elements.
    images: &'a ImageMap,
    /// Counter and quote state. Boxes are generated in tree order exactly once, which is the
    /// order counters are defined in (see [`crate::counters`]).
    counters: RefCell<Counters>,
    /// The tree-order keys of the elements (see [`tree_order_keys`]), by node slot.
    orders: Vec<[u32; 3]>,
    /// The block cache of the previous pass (see [`build_root`]).
    blocks: Option<&'a RefCell<crate::block_cache::Store>>,
    /// The kept boxes of the previous pass (see [`build_root`]).
    kept: Option<&'a RefCell<crate::box_reuse::Store>>,
    /// Emptied child lists of finished containers (see [`Builder::container`]): the next
    /// container collects into one of them instead of allocating its own. At most
    /// [`MAX_SPARE_LISTS`] lists of at most [`MAX_SPARE_CHILDREN`] slots each are kept.
    spare: RefCell<Vec<Vec<Child>>>,
    /// How many SVG `<use>` references [`Builder::collect_use`] may still follow in this box
    /// generation (see [`MAX_USE_EXPANSIONS`]).
    use_budget: Cell<usize>,
    /// How many more boxes [`Builder::check_kept`] may check in this box generation (see
    /// [`crate::box_reuse::MAX_CHECKS`]); none left, kept boxes are not used.
    checks_left: Cell<usize>,
    /// The element whose kept box [`Builder::check_kept`] checks: generated text with quotes is
    /// computed only in the walk of its own inline content, which is in tree order (see
    /// [`Builder::generated_text`]).
    kept_root: Cell<Option<NodeId>>,
    /// The quote depth and computed text budget before the first generated text that is not
    /// strings only was computed in the current check (see [`Builder::reused`]).
    render_state: Cell<Option<(usize, usize)>>,
    /// The whole counter state before the first `::before` or `::after` with counter properties
    /// of its own applied them in the current check (see [`Builder::generated_text`]), for
    /// [`Builder::reused`] to put back when the check fails.
    saved_counters: RefCell<Option<Counters>>,
    /// Whether the current check entered the counter frame of the kept root's children (for a
    /// `counter-reset` of the root's own `::before` or `::after`), which [`Builder::reused`]
    /// leaves when the check succeeds.
    root_frame: Cell<bool>,
    /// The first element in tree order with each `id`, for SVG `<use>` references (see
    /// [`Builder::element_by_id`]). Built on the first lookup, so a document without `<use>`
    /// never pays for it. The ids are page-controlled, so the map keeps std's randomly keyed
    /// hasher.
    ids: OnceCell<HashMap<(NodeId, &'a str), NodeId>>,
}

/// Most SVG `<use>` shadow trees a box generation follows: the references are bounded so that
/// an adversarial document cannot make box generation quadratic or exponential.
const MAX_USE_EXPANSIONS: usize = 64;
/// A kept box to check in [`Builder::check_kept`]: its element, the element's style, the depth
/// box generation gets for it, and the box.
type KeptCheck<'s, 'b> = (NodeId, &'s SharedStyle, usize, &'b mut BoxNode);

/// An inline element around the walk of [`Builder::same_inline_content`]: the element, its
/// style, the opacity of the inline elements around its text, the depth `collect` gets for it,
/// its children not yet walked, whether it has an inline box and whether a pseudo-element
/// opened a counter frame for its children.
type InlineFrame<'s> = (
    NodeId,
    &'s SharedStyle,
    f32,
    usize,
    lode_dom::FlatChildren<'s>,
    bool,
    bool,
);

/// Most emptied child lists a [`Builder`] keeps for reuse.
const MAX_SPARE_LISTS: usize = 64;
/// Largest capacity of an emptied child list a [`Builder`] keeps for reuse.
const MAX_SPARE_CHILDREN: usize = 4 * RESERVED_CHILDREN;

impl Builder<'_> {
    /// The tree-order key of the box of element `el`.
    fn order(&self, el: NodeId) -> crate::BoxOrder {
        self.orders.get(el.index()).map_or(0, |k| k[0]).into()
    }

    /// The tree-order key of the box of `el`'s `::before` or `::after`.
    fn pseudo_order(&self, el: NodeId, which: PseudoElement) -> crate::BoxOrder {
        let k = self.orders.get(el.index());
        crate::BoxOrder {
            key: match which {
                PseudoElement::After => k.map_or(0, |k| k[2]),
                // Between `::before` (k[1]) and the descendants written after it.
                PseudoElement::DetailsContent => k.map_or(0, |k| k[1].saturating_add(1)),
                _ => k.map_or(0, |k| k[1]),
            },
            pseudo: Some(el),
        }
    }

    /// Applies the counter properties of an element that generates a box (before its
    /// `::before` and its children) and returns its `list-item` counter, the number of its
    /// marker.
    #[inline(never)]
    fn enter(&self, el: NodeId, style: &SharedStyle) -> i32 {
        let info = list_info(self.doc, self.styles, el, style.display);
        self.counters.borrow_mut().apply(
            &style.counter_reset,
            &style.counter_increment,
            &style.counter_set,
            &info,
        )
    }

    /// The first-line style of text directly inside `el`, for a text item with opacity `alpha`.
    fn first_line_text(&self, el: NodeId, alpha: f32) -> Option<SharedStyle> {
        crate::zoom::first_line(self.styles, el).map(|f| boxed_text_style(&f, alpha))
    }

    fn block(&self, el: NodeId, style: &SharedStyle, depth: usize) -> BoxNode {
        self.container(BoxKind::Block, el, style, depth)
    }

    fn container(&self, kind: BoxKind, el: NodeId, style: &SharedStyle, depth: usize) -> BoxNode {
        match self.rendered_legend(el, style) {
            Some(legend) => self.fieldset(kind, el, legend, style, depth),
            // It contains its floats, like any formatting context.
            None if style.display == Display::Block
                && self.doc.is_html_element(el)
                && self.doc.is_element(el, "fieldset") =>
            {
                self.principal(kind, el, &fieldset_frame(style), depth)
            }
            None => self.principal(kind, el, style, depth),
        }
    }

    /// The rendered legend of the `fieldset` `el` (HTML §15.3.13): its first `legend` child, when
    /// that is in flow and does not float.
    fn rendered_legend(&self, el: NodeId, style: &SharedStyle) -> Option<NodeId> {
        let html = |n: NodeId, name: &str| {
            self.doc
                .element(n)
                .is_some_and(|e| e.namespace == lode_dom::Namespace::Html && e.name == name)
        };
        if !html(el, "fieldset") {
            return None;
        }
        self.doc.flat_children(el).find(|&c| {
            html(c, "legend")
                && crate::zoom::shared(self.styles, c).is_some_and(|s| {
                    !matches!(s.display, Display::None | Display::Contents)
                        && !is_out_of_flow(&s)
                        && s.float == lode_css::Float::None
                        // A border as thick as that would have the legend in its middle.
                        && style.border_width.top <= s.font_size
                })
        })
    }

    /// The box of the `fieldset` `el` with the rendered legend `legend`: the legend, over the top
    /// border, and an anonymous box with the rest, whose top padding is that of the fieldset.
    #[inline(never)]
    fn fieldset(
        &self,
        kind: BoxKind,
        el: NodeId,
        legend: NodeId,
        style: &SharedStyle,
        depth: usize,
    ) -> BoxNode {
        let mut b = self.principal(kind, el, style, depth);
        let BoxContent::Blocks(children) = &mut b.content else {
            return b;
        };
        let Some(at) = children.iter().position(|c| c.node == Some(legend)) else {
            return b;
        };
        let mut top = children.remove(at);
        for a in &mut b.abs {
            if a.anchor > at {
                a.anchor -= 1;
            }
        }
        let padding = match style.padding.top {
            lode_css::LengthPercentage::Px(v) => v,
            _ => 0.0,
        };
        let up = padding + style.border_width.top;
        top.style =
            SharedStyle::derived(&top.style, derive::LEGEND | u64::from(up.to_bits()), |s| {
                let mut s = s.clone();
                s.margin.top = LengthPercentageAuto::Px(-up);
                if matches!(s.width, LengthPercentageAuto::Auto) {
                    s.size_keywords.width = lode_css::SizeKeyword::FitContent;
                }
                s
            });
        let frame = fieldset_frame(style);
        b.style = SharedStyle::derived(style, derive::FIELDSET_CONTENT, |s| {
            let mut inner = anonymous_style(s);
            let zero = lode_css::LengthPercentage::Px(0.0);
            inner.padding = lode_css::Edges {
                top: s.padding.top.clone(),
                right: zero.clone(),
                bottom: zero.clone(),
                left: zero,
            };
            inner.display = match s.display {
                Display::Flex | Display::InlineFlex => Display::Flex,
                Display::Grid | Display::InlineGrid => Display::Grid,
                _ => Display::FlowRoot,
            };
            if inner.display != Display::FlowRoot {
                inner.flex_direction = s.flex_direction;
                inner.flex_wrap = s.flex_wrap;
                inner.align_items = s.align_items;
                inner.align_content = s.align_content;
                inner.justify_content = s.justify_content;
                inner.justify_items = s.justify_items;
                inner.row_gap = s.row_gap.clone();
                inner.column_gap = s.column_gap.clone();
                inner.grid_template_columns = s.grid_template_columns.clone();
                inner.grid_template_rows = s.grid_template_rows.clone();
                inner.grid_columns_extra = s.grid_columns_extra.clone();
                inner.grid_rows_extra = s.grid_rows_extra.clone();
                inner.grid_template_areas = s.grid_template_areas.clone();
                inner.grid_auto_columns = s.grid_auto_columns.clone();
                inner.grid_auto_rows = s.grid_auto_rows.clone();
                inner.grid_auto_flow = s.grid_auto_flow;
            }
            inner
        });
        b.kind = BoxKind::AnonymousBlock;
        b.node = None;
        let order = std::mem::take(&mut b.order);
        BoxNode {
            kind,
            node: Some(el),
            order,
            style: frame,
            content: BoxContent::Blocks(vec![top, b]),
            extra: Some(Box::new(BoxExtra::Decor(ControlMark::Fieldset))),
            abs: Vec::new(),
            first_line: None,
            inline_relative: None,
        }
    }

    /// The box of `el` for [`Self::container`] without a rendered legend.
    fn principal(&self, kind: BoxKind, el: NodeId, style: &SharedStyle, depth: usize) -> BoxNode {
        // Keep the principal box. Stop before generated content, replaced content,
        // table fixup or the collection of out-of-flow descendants.
        if style.content_visibility == lode_css::ContentVisibility::Hidden {
            let mut empty = column_leaf(el, self.order(el), style);
            empty.kind = kind;
            return empty;
        }
        // An `<img>`, `progress`, `meter`, `range` or `color` input is a replaced element: no
        // children, no `::before` / `::after`. A checkbox or radio button has them, over its
        // mark: pages draw their own with `appearance: none`.
        let mark = self.check_mark(el);
        let is_check = matches!(
            mark,
            Some(ControlMark::Checkbox { .. } | ControlMark::Radio { .. })
        );
        let mark = mark.filter(|_| !is_check);
        // An element whose `content` is an image is replaced by it, once it is there.
        if let Some(image) = style.content_image()
            && self.images.urls.contains_key(image)
        {
            let item = style.content.as_ref().and_then(|c| c.first());
            return BoxNode {
                kind,
                node: Some(el),
                order: self.order(el),
                style: boxed_clone(style),
                content: BoxContent::Blocks(Vec::new()),
                extra: item.map(|i| self.content_image(i, style)),
                abs: Vec::new(),
                first_line: None,
                inline_relative: None,
            };
        }
        if mark.is_some()
            || self.doc.element(el).is_some_and(|e| {
                matches!(e.name.as_str(), "canvas" | "video")
                    || lode_dom::forms::is_image(e)
                    || self.replaced_svg(el, e)
            })
        {
            let entry = self.images.get(&el);
            if mark.is_none()
                && entry.is_none()
                && let Some(alt) = self.alt_text(el)
            {
                return self.alt_box(kind, el, style, alt);
            }
            return BoxNode {
                kind,
                node: Some(el),
                order: self.order(el),
                style: boxed_clone(style),
                content: BoxContent::Blocks(Vec::new()),
                extra: Some(Box::new(BoxExtra::Replaced(ReplacedContent {
                    // `image-orientation: none` shows the pixels (and the size) as stored in
                    // the file; `from-image` (initial) the upright ones.
                    image: entry.and_then(|e| e.image_for(style.image_orientation)),
                    canvas_size: (self.doc.is_element(el, "canvas")
                        || (self.doc.is_element(el, "video") && entry.is_none()))
                    .then(|| self.doc.canvas_size(el)),
                    control: mark,
                    density: entry.map_or(1.0, |e| crate::replaced::sane_density(e.density)),
                    svg: self
                        .doc
                        .element(el)
                        .filter(|e| e.namespace == lode_dom::Namespace::Svg)
                        .map(|e| crate::replaced::SvgSize::of(e, style)),
                }))),
                abs: Vec::new(),
                first_line: None,
                inline_relative: None,
            };
        }
        // The inside of a text field, a button-like input or a select is not up to `display`.
        let block = match style.display {
            Display::Flex | Display::Grid | Display::GridLanes | Display::Table => {
                Some(Display::Block)
            }
            Display::InlineFlex
            | Display::InlineGrid
            | Display::InlineGridLanes
            | Display::InlineTable => Some(Display::InlineBlock),
            _ => None,
        };
        if let Some(display) = block
            && !is_check
            && self.doc.element(el).is_some_and(|e| {
                e.namespace == lode_dom::Namespace::Html
                    && matches!(e.name.as_str(), "input" | "select" | "textarea")
            })
        {
            let style =
                SharedStyle::derived(style, derive::DISPLAY | display as u64, |s| ComputedStyle {
                    display,
                    ..s.clone()
                });
            return self.principal(kind, el, &style, depth);
        }
        match style.display {
            // What a text field, a drop-down or a button that is an `input` shows is no item of
            // a container: it is laid out as in a block.
            Display::Flex
            | Display::InlineFlex
            | Display::Grid
            | Display::InlineGrid
            | Display::GridLanes
            | Display::InlineGridLanes
                if !is_check && self.is_field(el) =>
            {
                return self.principal(kind, el, &field_block(style), depth);
            }
            Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid => {
                return self.flex_container(kind, el, style, depth);
            }
            // A `grid-lanes` container has grid items in either lanes direction.
            Display::GridLanes | Display::InlineGridLanes if style.is_grid_layout() => {
                return self.flex_container(kind, el, style, depth);
            }
            Display::Table | Display::InlineTable => {
                return self.table_box(kind, el, style, depth, Level::Table);
            }
            Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup => {
                return self.table_box(kind, el, style, depth, Level::Group);
            }
            Display::TableRow => return self.table_box(kind, el, style, depth, Level::Row),
            _ => {}
        }
        // A list a finished container emptied (the borrow ends before `collect` recurses), else
        // a new one with about one slot per DOM child (more when inline elements are flattened
        // into the list): growing the vector would move the (large) child boxes again at every
        // doubling. Capped, so that many children without boxes (comments, `display: none`)
        // reserve nothing large.
        let spare = self.spare.borrow_mut().pop();
        let mut children = spare.unwrap_or_else(|| {
            Vec::with_capacity(self.doc.flat_children(el).take(RESERVED_CHILDREN).count())
        });
        if !self.control_children(el, style, &mut children) {
            self.collect(el, style, 1.0, depth, &mut children);
        }
        let (mut content, mut abs) = group_from(&mut children, style, self.doc);
        // `group_from` emptied the list: keep it for the next container.
        let mut spare = self.spare.borrow_mut();
        if children.is_empty()
            && children.capacity() <= MAX_SPARE_CHILDREN
            && spare.len() < MAX_SPARE_LISTS
        {
            spare.push(children);
        }
        drop(spare);
        crate::first_letter::apply(self.doc, self.styles, el, style, &mut content, &mut abs);
        let first_line = crate::first_line::apply(self.doc, self.styles, el, &mut content);
        BoxNode {
            kind,
            node: Some(el),
            order: self.order(el),
            style: boxed_clone(style),
            content,
            extra: self
                .select_arrow(el)
                .or_else(|| self.check_mark(el).filter(|_| is_check))
                .or_else(|| self.picker(el))
                .map(|m| Box::new(BoxExtra::Decor(m))),
            abs,
            first_line,
            inline_relative: None,
        }
    }

    /// The `alt` text of a broken `<img>` or image button `el` that shows it: non-empty after trimming ASCII
    /// white space, cut to [`crate::replaced::MAX_ALT_CHARS`] characters.
    fn alt_text(&self, el: NodeId) -> Option<Arc<str>> {
        let e = self.doc.element(el)?;
        // `alt` means nothing on other elements, such as the `<svg>` of an icon library.
        if !(self.doc.is_element(el, "img") || self.doc.is_element(el, "input")) {
            return None;
        }
        let alt = match e.attr("alt") {
            Some(alt) => alt,
            None if e.name == "input" => "Submit",
            None => return None,
        };
        let alt = alt.trim_matches(|c: char| c.is_ascii_whitespace());
        if alt.is_empty() {
            return None;
        }
        Some(Arc::from(
            alt.chars()
                .take(crate::replaced::MAX_ALT_CHARS)
                .collect::<String>(),
        ))
    }

    /// The fallback icon belongs to the layout tree only. It never enters
    /// the element's decoded image state or the resource loader.
    #[inline(never)]
    fn alt_icon(&self, el: NodeId, style: &SharedStyle) -> Child {
        let mut icon = boxed_inherit(style);
        // A label which cannot fit beside the icon starts immediately below
        // it, without an extra line-height strut.
        icon.display = Display::Block;
        icon.float = lode_css::Float::InlineStart;
        icon.width = LengthPercentageAuto::Px(16.0);
        icon.height = LengthPercentageAuto::Px(16.0);
        Child::Block(BoxNode {
            kind: BoxKind::Block,
            node: None,
            order: self.order(el),
            style: icon,
            content: BoxContent::Blocks(Vec::new()),
            extra: Some(Box::new(BoxExtra::Replaced(ReplacedContent {
                image: Some(crate::replaced::missing_image_icon()),
                canvas_size: None,
                control: None,
                density: 1.0,
                svg: None,
            }))),
            abs: Vec::new(),
            first_line: None,
            inline_relative: None,
        })
    }

    /// The text of a `<wbr>`: a zero width space, where a line can break (HTML §15.3.6).
    #[inline(never)]
    fn word_break(el: NodeId, style: &SharedStyle) -> Child {
        // It is a place to break even in `nowrap` text, and gets no letter spacing.
        let style = SharedStyle::derived(style, derive::WORD_BREAK, |s| {
            let mut s = text_style(s, 1.0);
            s.text_wrap_mode = lode_css::TextWrapMode::Wrap;
            s.letter_spacing = 0.0;
            s
        });
        Child::Inline(InlineItem::Text {
            node: el,
            style,
            generated: Some(Arc::from("\u{200B}")),
            first_line: None,
            option_selected: false,
        })
    }

    /// The box of a broken image with nonempty alternative text.
    #[inline(never)]
    fn alt_box(&self, kind: BoxKind, el: NodeId, style: &SharedStyle, alt: Arc<str>) -> BoxNode {
        let text = Child::Inline(InlineItem::Text {
            node: el,
            style: shared_text_style(style, 1.0),
            generated: Some(alt),
            first_line: None,
            option_selected: false,
        });
        let mut fallback = boxed_clone(style);
        // Standards-mode inline fallback represents text. Even a pair of
        // dimensions on the unavailable image must not size that text.
        if style.display == Display::Inline && !self.doc.quirks_mode() {
            fallback.width = LengthPercentageAuto::Auto;
            fallback.height = LengthPercentageAuto::Auto;
            fallback.aspect_ratio = None;
        }
        // Clip the label to a constrained box without changing the baseline
        // or overriding an author's scroll container.
        if fallback.width != LengthPercentageAuto::Auto
            && !fallback.overflow_x.is_scrollable()
            && !fallback.overflow_y.is_scrollable()
        {
            fallback.overflow_x = lode_css::Overflow::Clip;
            fallback.overflow_y = lode_css::Overflow::Clip;
        }
        let (content, abs) = group(
            vec![self.alt_icon(el, &fallback), text],
            &fallback,
            self.doc,
        );
        BoxNode {
            kind,
            node: Some(el),
            order: self.order(el),
            style: fallback,
            content,
            extra: None,
            abs,
            first_line: None,
            inline_relative: None,
        }
    }

    /// The mark of a checkbox or radio button `el` (HTML §15.5.9): drawn in its 13 x 13 box; of a
    /// `progress`, `meter`, `range` or `color` control (§15.5.11 to 15.5.14); of an `<iframe>`.
    fn check_mark(&self, el: NodeId) -> Option<ControlMark> {
        let d = self.doc.element(el)?;
        let permille = |f: f64| (f * 1000.0).round().clamp(0.0, 1000.0) as u16;
        if d.namespace == lode_dom::Namespace::Html {
            match d.name.as_str() {
                "progress" => {
                    return Some(ControlMark::Progress {
                        permille: lode_dom::forms::progress_fraction(self.doc, el).map(permille),
                    });
                }
                "meter" => {
                    let m = lode_dom::forms::meter_state(self.doc, el)?;
                    return Some(ControlMark::Meter {
                        permille: permille(m.fraction),
                        region: m.region,
                    });
                }
                "iframe" => return Some(ControlMark::Frame),
                _ => {}
            }
        }
        // Only an `<input>` gets past here: its state is looked up then, not for every element.
        let ty = lode_dom::forms::input_type(d)?;
        let (checked, disabled) = (
            lode_dom::forms::is_checked(self.doc, el),
            lode_dom::forms::is_disabled(self.doc, el),
        );
        match ty {
            lode_dom::forms::InputType::Checkbox => {
                Some(ControlMark::Checkbox { checked, disabled })
            }
            lode_dom::forms::InputType::Radio => Some(ControlMark::Radio { checked, disabled }),
            lode_dom::forms::InputType::Range => {
                let p = lode_dom::forms::range_params(d);
                let v = lode_dom::forms::range_value(self.doc, el)?;
                Some(ControlMark::Range {
                    permille: permille(p.fraction(v)),
                    disabled,
                })
            }
            lode_dom::forms::InputType::Color => Some(ControlMark::Color {
                rgb: lode_dom::forms::current_color_rgb(self.doc, el)?,
                disabled,
            }),
            _ => None,
        }
    }

    /// The sign of a date or time input that the user can change.
    fn picker(&self, el: NodeId) -> Option<ControlMark> {
        use lode_dom::date_fields::Kind;
        let kind = Kind::of(self.doc.element(el)?)?;
        lode_dom::forms::is_read_write(self.doc, el).then_some(ControlMark::Picker {
            clock: kind == Kind::Time,
        })
    }

    /// Whether `el` is an `input`, a `textarea` or a `select`.
    fn is_field(&self, el: NodeId) -> bool {
        self.doc.element(el).is_some_and(|d| {
            d.namespace == lode_dom::Namespace::Html
                && matches!(d.name.as_str(), "input" | "textarea" | "select")
        })
    }

    /// Whether `el` is an `input` that text is typed into.
    fn is_text_input(&self, el: NodeId) -> bool {
        (self.doc.element(el)).is_some_and(|d| {
            lode_dom::forms::input_type(d).is_some_and(lode_dom::forms::InputType::is_text_field)
        })
    }

    /// Whether `el` is a `select` that is a drop-down.
    fn is_menu(&self, el: NodeId) -> bool {
        self.doc.element(el).is_some_and(|d| {
            d.namespace == lode_dom::Namespace::Html
                && d.name == "select"
                && !lode_dom::forms::select_is_list_box(d)
        })
    }

    /// The arrow of a `select` drop-down (a list box has none).
    fn select_arrow(&self, el: NodeId) -> Option<ControlMark> {
        self.is_menu(el).then(|| ControlMark::SelectArrow {
            labels: crate::block::menu_labels(self.doc, el),
            disabled: lode_dom::forms::is_disabled(self.doc, el),
        })
    }

    /// The content of a text field, push button, `textarea` or `select` (HTML §15.5): one text
    /// item with what the control shows ([`lode_dom::forms::control_text`], bounded). A list
    /// box `select` (`multiple`, or `size` above 1; HTML §4.10.7) gets block rows instead (see
    /// [`Self::list_box_children`]: one per shown `option` and `optgroup` label, each option
    /// marked selected when it is selected). A placeholder takes its style from `::placeholder`
    /// (color, font properties and opacity); without a matching rule it keeps the default grey.
    /// Returns false for other elements, which lay out their children.
    #[inline(never)]
    fn control_children(&self, el: NodeId, style: &SharedStyle, out: &mut Vec<Child>) -> bool {
        if self.is_menu(el) {
            // The label is in a box of its own, with room for the arrow after it when it is drawn.
            let label = SharedStyle::derived(style, derive::MENU_LABEL, menu_label_style);
            let mut inner = Vec::new();
            self.control_text_items(el, &label, &mut inner);
            let mut items = Vec::with_capacity(inner.len());
            items.extend(inner.into_iter().filter_map(|c| match c {
                Child::Inline(i) => Some(i),
                _ => None,
            }));
            let mut b = anonymous_block(&label, items);
            b.style = label;
            out.push(Child::Block(b));
            return true;
        }
        if let Some(e) = self.doc.element(el)
            && lode_dom::forms::input_type(e) == Some(lode_dom::forms::InputType::File)
        {
            let [one, more] = lode_dom::forms::FILE_BUTTON_TEXT;
            let text = if e.attr("multiple").is_some() {
                more
            } else {
                one
            };
            let disabled = lode_dom::forms::is_disabled(self.doc, el);
            let key = derive::FILE_BUTTON | u64::from(disabled);
            let button = SharedStyle::derived(style, key, |s| file_button_style(s, disabled));
            let label = InlineItem::Text {
                node: el,
                style: shared_text_style(&button, 1.0),
                generated: Some(Arc::from(text)),
                first_line: None,
                option_selected: false,
            };
            let mut node = anonymous_block(&button, vec![label]);
            node.style = button;
            out.push(Child::Inline(InlineItem::Atomic(Box::new(AtomicItem {
                node,
                wrap: false,
                intrinsic: Cell::new(None),
            }))));
        }
        self.control_text_items(el, style, out)
    }

    /// The text of [`Self::control_children`].
    #[inline(never)]
    fn control_text_items(&self, el: NodeId, style: &SharedStyle, out: &mut Vec<Child>) -> bool {
        if self.doc.element(el).is_some_and(|d| {
            d.namespace == lode_dom::Namespace::Html
                && d.name == "select"
                && lode_dom::forms::select_is_list_box(d)
        }) {
            self.list_box_children(el, style, out);
            return true;
        }
        if let Some(fields) = lode_dom::date_fields::date_fields(self.doc, el) {
            let text_style = shared_text_style(style, 1.0);
            let field = SharedStyle::derived(style, derive::DATE_FIELD, date_field_style);
            for piece in fields.pieces() {
                let text = Child::Inline(InlineItem::Text {
                    node: el,
                    style: text_style.clone(),
                    generated: Some(Arc::from(piece.text)),
                    first_line: None,
                    option_selected: false,
                });
                if piece.field.is_some() {
                    out.push(Child::Inline(open_item(el, &field, 1.0, None)));
                    out.push(text);
                    out.push(Child::Inline(InlineItem::Close));
                } else {
                    out.push(text);
                }
            }
            return true;
        }
        let Some(ct) = lode_dom::forms::control_text(self.doc, el) else {
            return false;
        };
        // Only a control showing actual placeholder text takes the `::placeholder` style.
        let has_placeholder = ct.placeholder && !ct.text.is_empty();
        // An empty field, button or select keeps the height of one line (browsers give the inner
        // editor a line): a no-break space holds it, in any `white-space` mode. A button is as wide
        // as its text, so there it is one without a width.
        let text = if ct.text.is_empty() {
            let button = (self.doc.element(el)).is_some_and(|e| {
                e.name == "input"
                    && lode_dom::forms::input_type(e)
                        .is_some_and(lode_dom::forms::InputType::is_push_button)
            });
            if button { "\u{200B}" } else { "\u{A0}" }.to_owned()
        } else {
            ct.text
        };
        {
            let mut wrap = false;
            let mut ts = match has_placeholder
                .then(|| self.styles.placeholder_style(el))
                .flatten()
            {
                Some(ps) => {
                    // The placeholder's own opacity applies to its text; the control's opacity
                    // still fades the whole box.
                    let alpha = ps.opacity.clamp(0.0, 1.0);
                    // Preserve backgrounds and decorations on a real inline
                    // wrapper. The anonymous text only inherits text properties.
                    if !ps.background_color.is_transparent()
                        || !ps.background_image.is_empty()
                        || ps.text_decoration_line != Default::default()
                    {
                        out.push(Child::Inline(open_item(el, &boxed_copy(ps), alpha, None)));
                        wrap = true;
                    }
                    boxed_text_style(ps, alpha)
                }
                None => {
                    let mut ts = shared_text_style(style, 1.0);
                    if ct.placeholder {
                        ts.color = lode_css::Color {
                            r: 117,
                            g: 117,
                            b: 117,
                            a: 255,
                        };
                    }
                    ts
                }
            };
            // One line as high as the control's own font (see `InlineContext::fit_fallback`); no
            // other text has an `appearance`.
            if self.is_menu(el) {
                ts.appearance = MENU_LINE;
            } else if self.is_text_input(el) {
                ts.appearance = lode_css::Appearance::Auto;
            }
            out.push(Child::Inline(InlineItem::Text {
                node: el,
                style: ts,
                generated: Some(Arc::from(text)),
                first_line: None,
                option_selected: false,
            }));
            if wrap {
                out.push(Child::Inline(InlineItem::Close));
            }
        }
        true
    }

    /// The rows of a list box `select` `el`: one block box per shown `option` (the labels from
    /// [`lode_dom::forms::list_box_rows`], styled with the option's computed style), grouped in
    /// a block box per shown `optgroup` (styled with the group's computed style) with a
    /// non-selectable label row above its options when the group's `label` is not empty. An
    /// author rule styles an option or group like any block (background, colour, font, padding,
    /// borders and margins); the label row inherits the group's computed text properties and
    /// `display: none` hides the option or group. A list box without shown rows holds a single
    /// no-break space so it keeps one line.
    #[inline(never)]
    fn list_box_children(&self, el: NodeId, style: &SharedStyle, out: &mut Vec<Child>) {
        let is = |n: NodeId, name: &str| {
            self.doc
                .element(n)
                .is_some_and(|e| e.namespace == lode_dom::Namespace::Html && e.name == name)
        };
        let rows = lode_dom::forms::list_box_rows(self.doc, el);
        let mut by_option: HashMap<NodeId, &lode_dom::forms::ListBoxRow> =
            HashMap::with_capacity(rows.len());
        let mut by_group: HashMap<NodeId, &str> = HashMap::new();
        for row in &rows {
            match row {
                lode_dom::forms::ListBoxRow::Option { option, .. } => {
                    by_option.insert(*option, row);
                }
                lode_dom::forms::ListBoxRow::Group { group, text } => {
                    by_group.insert(*group, text);
                }
            }
        }
        let mut any = false;
        for c in self.doc.children(el) {
            if is(c, "option") {
                if let Some(lode_dom::forms::ListBoxRow::Option { text, selected, .. }) =
                    by_option.get(&c)
                    && self.option_shown(c)
                {
                    out.push(Child::Block(self.list_row(c, text, *selected, style)));
                    any = true;
                }
            } else if is(c, "optgroup") {
                let hidden = self
                    .styles
                    .shared(c)
                    .is_some_and(|s| s.display == Display::None);
                if hidden {
                    continue;
                }
                let mut group = Vec::new();
                if let Some(text) = by_group.get(&c) {
                    group.push(self.list_group_label(c, text, style));
                }
                for o in self.doc.children(c) {
                    if is(o, "option")
                        && let Some(lode_dom::forms::ListBoxRow::Option { text, selected, .. }) =
                            by_option.get(&o)
                        && self.option_shown(o)
                    {
                        group.push(self.list_row(o, text, *selected, style));
                    }
                }
                if !group.is_empty() {
                    out.push(Child::Block(self.list_group(c, group, style)));
                    any = true;
                }
            }
        }
        if !any {
            out.push(Child::Inline(InlineItem::Text {
                node: el,
                style: shared_text_style(style, 1.0),
                generated: Some(Arc::from("\u{A0}")),
                first_line: None,
                option_selected: false,
            }));
        }
    }

    /// The derived style of a list-box row box `node`: its computed style with `display: block`
    /// (a row is always a block), or the select's style when the element has none.
    fn list_row_style(&self, node: NodeId, fallback: &SharedStyle, key: u64) -> SharedStyle {
        match self.styles.shared(node) {
            Some(s) if s.display == Display::Block => s.clone(),
            Some(s) => SharedStyle::derived(s, key, |s| {
                let mut s = s.clone();
                s.display = Display::Block;
                s
            }),
            None => fallback.clone(),
        }
    }

    /// One option row of a list box.
    fn list_row(
        &self,
        option: NodeId,
        text: &str,
        selected: bool,
        parent: &SharedStyle,
    ) -> BoxNode {
        let style = self.list_row_style(option, parent, derive::LIST_ROW);
        let text = if text.is_empty() {
            Arc::from("\u{A0}")
        } else {
            Arc::from(text)
        };
        let item = InlineItem::Text {
            node: option,
            style: shared_text_style(&style, 1.0),
            generated: Some(text),
            first_line: None,
            option_selected: selected,
        };
        BoxNode {
            kind: BoxKind::Block,
            node: Some(option),
            order: self.order(option),
            style,
            content: BoxContent::Inline(vec![item]),
            extra: None,
            abs: Vec::new(),
            inline_relative: None,
            first_line: None,
        }
    }

    /// The non-selectable label row of an `optgroup` in a list box. It is an anonymous block
    /// whose style inherits the group's computed properties (colour, font, line height, white
    /// space, text decoration and the rest), with the group's own box decoration left on the
    /// group box around it; the generated text belongs to the group so a pointer over the label
    /// hits the `optgroup`.
    fn list_group_label(&self, group: NodeId, text: &str, parent: &SharedStyle) -> BoxNode {
        let group_style = self.list_row_style(group, parent, derive::LIST_GROUP);
        let style = SharedStyle::derived(&group_style, derive::LIST_LABEL, |s| {
            let mut s = ComputedStyle::inherit_from(s);
            s.display = Display::Block;
            s
        });
        let text = if text.is_empty() {
            Arc::from("\u{A0}")
        } else {
            Arc::from(text)
        };
        let item = InlineItem::Text {
            node: group,
            style: shared_text_style(&style, 1.0),
            generated: Some(text),
            first_line: None,
            option_selected: false,
        };
        BoxNode {
            kind: BoxKind::Block,
            node: None,
            order: crate::BoxOrder::default(),
            style,
            content: BoxContent::Inline(vec![item]),
            extra: None,
            abs: Vec::new(),
            inline_relative: None,
            first_line: None,
        }
    }

    /// An `optgroup` box of a list box, around its option rows.
    fn list_group(&self, group: NodeId, rows: Vec<BoxNode>, parent: &SharedStyle) -> BoxNode {
        let style = self.list_row_style(group, parent, derive::LIST_GROUP);
        BoxNode {
            kind: BoxKind::Block,
            node: Some(group),
            order: self.order(group),
            style,
            content: BoxContent::Blocks(rows),
            extra: None,
            abs: Vec::new(),
            inline_relative: None,
            first_line: None,
        }
    }

    /// Whether an `option` of a list box paints a row: neither it nor its `optgroup` parent is
    /// `display: none` (an author rule; the presentational hint shows it inside a list box).
    fn option_shown(&self, option: NodeId) -> bool {
        if self
            .styles
            .shared(option)
            .is_some_and(|s| s.display == Display::None)
        {
            return false;
        }
        let group = self.doc.flat_parent(option).filter(|&p| {
            self.doc
                .element(p)
                .is_some_and(|e| e.namespace == lode_dom::Namespace::Html && e.name == "optgroup")
        });
        group.is_none_or(|g| {
            self.styles
                .shared(g)
                .is_some_and(|s| s.display != Display::None)
        })
    }

    /// A table, row group or row: its children fixed up for `level` (see [`fix_children`]).
    #[inline(never)]
    fn table_box(
        &self,
        kind: BoxKind,
        el: NodeId,
        style: &SharedStyle,
        depth: usize,
        level: Level,
    ) -> BoxNode {
        let mut children = Vec::new();
        self.collect(el, style, 1.0, depth, &mut children);
        let (mut boxes, abs) = fix_children(level, children, style, self.doc);
        if level == Level::Table {
            order_table_children(&mut boxes);
        }
        let mut node = BoxNode {
            first_line: None,
            kind,
            node: Some(el),
            order: self.order(el),
            style: boxed_clone(style),
            content: BoxContent::Blocks(boxes),
            extra: None,
            abs,
            inline_relative: None,
        };
        if level == Level::Table && style.border_collapse == BorderCollapse::Collapse {
            collapse_table(&mut node, self.doc);
        }
        node
    }

    /// A `col` or `colgroup`: a box without content that only carries the style the table reads
    /// (`width`, background, collapsed borders); a column group's content is its `col` children
    /// (at most [`MAX_TABLE_COLUMNS`]; anything else in it generates nothing, CSS 2.1 §17.2.1).
    #[inline(never)]
    fn column_box(&self, el: NodeId, style: &SharedStyle) -> BoxNode {
        let mut cols = Vec::new();
        if style.display == Display::TableColumnGroup {
            for c in self.doc.flat_children(el) {
                if cols.len() >= MAX_TABLE_COLUMNS {
                    break;
                }
                let Some(cs) = crate::zoom::shared(self.styles, c) else {
                    continue;
                };
                if self.doc.element(c).is_some() && cs.display == Display::TableColumn {
                    cols.push(column_leaf(c, self.order(c), &cs));
                }
            }
        }
        let mut b = column_leaf(el, self.order(el), style);
        b.content = BoxContent::Blocks(cols);
        b
    }

    /// A flex or grid container (CSS Flexbox 1 §4, CSS Grid 1 §6): its in-flow children are the flex items, each
    /// blockified; every contiguous run of text becomes one anonymous item (a run of only
    /// collapsible white space generates none), `<br>` generates nothing.
    #[inline(never)]
    fn flex_container(
        &self,
        kind: BoxKind,
        el: NodeId,
        style: &SharedStyle,
        depth: usize,
    ) -> BoxNode {
        let mut items = Vec::new();
        let mut abs: Vec<AbsChild> = Vec::new();
        if style.webkit_box && depth < MAX_DEPTH {
            self.webkit_box_children(el, style, depth, &mut items, &mut abs);
        } else if depth < MAX_DEPTH {
            let mut run: Vec<InlineItem> = Vec::new();
            self.flex_children(el, style, style, depth, &mut run, &mut items, &mut abs);
            flush_anonymous(&mut run, &mut items, style, self.doc);
        }
        reorder_items(&mut items);
        BoxNode {
            first_line: None,
            kind,
            node: Some(el),
            order: self.order(el),
            style: boxed_clone(style),
            content: BoxContent::Blocks(items),
            // Only a checkbox or radio button gets here with a mark.
            extra: (self.is_field(el).then(|| self.check_mark(el)).flatten())
                .map(|m| Box::new(BoxExtra::Decor(m))),
            abs,
            inline_relative: None,
        }
    }

    /// The items of the `-webkit-box` container `el`. Unlike those of a flex container its inline
    /// children stay inline: what is between two blocks is one item.
    #[inline(never)]
    fn webkit_box_children(
        &self,
        el: NodeId,
        style: &SharedStyle,
        depth: usize,
        items: &mut Vec<BoxNode>,
        abs: &mut Vec<AbsChild>,
    ) {
        let mut children = Vec::new();
        self.collect(el, style, 1.0, depth, &mut children);
        // A float is an item too.
        for c in &mut children {
            if let Child::Block(b) = c {
                b.style.float = lode_css::Float::None;
            }
        }
        let (content, out_of_flow) = group(children, style, self.doc);
        *abs = out_of_flow;
        match content {
            BoxContent::Blocks(blocks) => *items = blocks,
            BoxContent::Inline(mut run) => {
                flush_anonymous(&mut run, items, style, self.doc);
                if let Some(item) = items.first_mut() {
                    // The markers of these are in the run.
                    item.abs = std::mem::take(abs);
                }
            }
        }
    }

    /// The flex items of the container (style `container`) that come from `el`'s children, with
    /// `el`'s own `::before` / `::after`: `el` is the container or, recursively, a
    /// `display: contents` child whose children are items in its place (CSS Display 3 §2.5);
    /// `text` is the style of `el`, which the text runs inherit.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn flex_children(
        &self,
        el: NodeId,
        container: &SharedStyle,
        text: &SharedStyle,
        depth: usize,
        run: &mut Vec<InlineItem>,
        items: &mut Vec<BoxNode>,
        abs: &mut Vec<AbsChild>,
    ) {
        self.counters.borrow_mut().enter_frame();
        self.flex_generated(el, PseudoElement::Before, container, run, items, abs);
        if self.doc.is_details(el) {
            let summary = self.doc.first_summary(el);
            if let Some(s) = summary {
                self.flex_child_node(el, container, text, depth, s, run, items, abs);
            }
            self.flex_details_content(el, container, text, depth, run, items, abs);
        } else {
            for c in self.doc.flat_children(el) {
                self.flex_child_node(el, container, text, depth, c, run, items, abs);
            }
        }
        self.flex_generated(el, PseudoElement::After, container, run, items, abs);
        self.counters.borrow_mut().exit_frame();
    }

    /// Appends the flex items generated by one child node `c` of `el` (see
    /// [`Builder::flex_children`]).
    #[allow(clippy::too_many_arguments)]
    fn flex_child_node(
        &self,
        _el: NodeId,
        container: &SharedStyle,
        text: &SharedStyle,
        depth: usize,
        c: NodeId,
        run: &mut Vec<InlineItem>,
        items: &mut Vec<BoxNode>,
        abs: &mut Vec<AbsChild>,
    ) {
        match self.doc.data(c) {
            NodeData::Text(_) => run.push(InlineItem::Text {
                node: c,
                style: shared_text_style(text, 1.0),
                generated: None,
                first_line: None,
                option_selected: false,
            }),
            NodeData::Element(e) => {
                let Some(cs) = crate::zoom::shared(self.styles, c) else {
                    return;
                };
                if !self.generates_boxes(e, &cs) {
                    return;
                }
                let n = self.enter(c, &cs);
                if is_br(e) {
                    run.push(InlineItem::LineBreak(cs.clear));
                    return;
                }
                if cs.display == Display::Contents {
                    if depth + 1 < MAX_DEPTH {
                        self.flex_children(c, container, &cs, depth + 1, run, items, abs);
                    }
                    return;
                }
                let scoped = cs.has_style_containment();
                if scoped {
                    self.counters.borrow_mut().enter_style_scope();
                }
                let b = self.flex_item(c, &cs, n, depth + 1);
                if is_out_of_flow(&cs) {
                    // CSS Flexbox §4.1: not a flex item. Its static position is the
                    // start of the container's content box (anchor 0).
                    abs.push(AbsChild { anchor: 0, node: b });
                } else {
                    flush_anonymous(run, items, container, self.doc);
                    items.push(b);
                }
                if scoped {
                    self.counters.borrow_mut().exit_style_scope();
                }
            }
            _ => {}
        }
    }

    /// The non-summary children of `host` as flex items of its `::details-content` wrapper.
    #[allow(clippy::too_many_arguments)]
    fn flex_details_children(
        &self,
        host: NodeId,
        container: &SharedStyle,
        text: &SharedStyle,
        depth: usize,
        run: &mut Vec<InlineItem>,
        items: &mut Vec<BoxNode>,
        abs: &mut Vec<AbsChild>,
    ) {
        let summary = self.doc.first_summary(host);
        for c in self.doc.flat_children(host) {
            if Some(c) == summary {
                continue;
            }
            self.flex_child_node(host, container, text, depth, c, run, items, abs);
        }
    }

    /// The `::details-content` slot of `host` in a flex or grid container.
    #[allow(clippy::too_many_arguments)]
    fn flex_details_content(
        &self,
        host: NodeId,
        container: &SharedStyle,
        text: &SharedStyle,
        depth: usize,
        run: &mut Vec<InlineItem>,
        items: &mut Vec<BoxNode>,
        abs: &mut Vec<AbsChild>,
    ) {
        let Some(ps) = crate::zoom::pseudo(self.styles, host, PseudoElement::DetailsContent) else {
            if depth + 1 < MAX_DEPTH {
                self.flex_details_children(host, container, text, depth + 1, run, items, abs);
            }
            return;
        };
        let ps: SharedStyle = ps;
        if ps.display == Display::None {
            return;
        }
        if ps.display == Display::Contents {
            if ps.content_visibility == lode_css::ContentVisibility::Hidden {
                return;
            }
            self.details_content_counters(&ps);
            let scoped = ps.has_style_containment();
            if scoped {
                self.counters.borrow_mut().enter_style_scope();
            }
            if depth + 1 < MAX_DEPTH {
                self.flex_details_children(host, container, text, depth + 1, run, items, abs);
            }
            if scoped {
                self.counters.borrow_mut().exit_style_scope();
            }
            return;
        }
        if depth + 1 >= MAX_DEPTH {
            return;
        }
        // As a flex item its display is blockified (CSS Flexbox 1 §4).
        let item_ps = blockified_pseudo(&ps);
        self.details_content_counters(&item_ps);
        let scoped = item_ps.has_style_containment();
        if scoped {
            self.counters.borrow_mut().enter_style_scope();
        }
        let mut b = self.details_content_box(host, &item_ps, text, depth + 1);
        if scoped {
            self.counters.borrow_mut().exit_style_scope();
        }
        if is_out_of_flow(&ps) {
            abs.push(AbsChild { anchor: 0, node: b });
        } else {
            b.kind = BoxKind::Block;
            flush_anonymous(run, items, container, self.doc);
            items.push(b);
        }
    }

    /// Whether the element `e` with style `cs` takes part in box generation: not `display: none`,
    /// and not `display: contents` on an element that has no children to promote (a replaced
    /// element, a form control or `<br>` computes to `none`, CSS Display 3 §2.5).
    fn generates_boxes(&self, e: &lode_dom::ElementData, cs: &SharedStyle) -> bool {
        match cs.display {
            Display::None => false,
            Display::Contents => {
                e.namespace != lode_dom::Namespace::Html
                    || !matches!(
                        e.name.as_str(),
                        "br" | "img"
                            | "input"
                            | "textarea"
                            | "select"
                            | "iframe"
                            | "video"
                            | "audio"
                            | "canvas"
                            | "meter"
                            | "progress"
                            | "hr"
                            | "wbr"
                    )
            }
            _ => true,
        }
    }

    /// The flex items generated by `el`'s `::before` / `::after`: generated text becomes an
    /// anonymous item of its own, a generated block or atomic box an item. Pending text of the
    /// container (`run`) is closed first, so the pseudo-element is never merged with it. An
    /// absolutely positioned one is not an item (CSS Flexbox 1 §4.1): it goes to `abs`, like an
    /// absolutely positioned element.
    #[inline(never)]
    fn flex_generated(
        &self,
        el: NodeId,
        which: PseudoElement,
        style: &SharedStyle,
        run: &mut Vec<InlineItem>,
        items: &mut Vec<BoxNode>,
        abs: &mut Vec<AbsChild>,
    ) {
        let mut out = Vec::new();
        self.generated(el, which, style, 1.0, &mut out);
        let ps = crate::zoom::pseudo(self.styles, el, which);
        let empty_inline = ps.as_ref().is_some_and(|ps| {
            ps.display == Display::Inline
                && ps.content.is_some()
                && self.doc.element(el).is_none_or(|e| e.name != "br")
        });
        if out.is_empty() && !empty_inline {
            return;
        }
        // `display: contents`: its text joins the neighbouring text run (CSS Display 3 §2.5).
        if ps
            .as_ref()
            .is_some_and(|ps| ps.display == Display::Contents)
        {
            run.extend(out.into_iter().filter_map(|c| match c {
                Child::Inline(i @ InlineItem::Text { .. }) => Some(i),
                _ => None,
            }));
            return;
        }
        if ps.as_ref().is_some_and(|ps| is_out_of_flow(ps)) {
            abs.extend(out.into_iter().filter_map(|c| match c {
                Child::Abs(node) => Some(AbsChild { anchor: 0, node }),
                _ => None,
            }));
            return;
        }
        flush_anonymous(run, items, style, self.doc);
        // An `inline` pseudo-element is blockified (CSS Flexbox 1 §4): its own box is the item,
        // with its background, padding and flex properties.
        if let Some(ps) = ps.as_ref().filter(|ps| ps.display == Display::Inline) {
            let texts: Vec<Child> = out
                .into_iter()
                .filter(|c| {
                    matches!(
                        c,
                        Child::Inline(InlineItem::Text { .. } | InlineItem::Atomic(_))
                    )
                })
                .collect();
            // Also without text: `content: ""` with a size and a mask is how icons are made.
            let (content, abs) = group(texts, ps, self.doc);
            let mut style = boxed_clone(ps);
            style.display = Display::Block;
            items.push(BoxNode {
                first_line: None,
                kind: BoxKind::Block,
                node: None,
                order: self.pseudo_order(el, which),
                style,
                content,
                abs,
                extra: None,
                inline_relative: None,
            });
            return;
        }
        let ps_order = ps.as_ref().map_or(0, |ps| ps.order);
        let ps_place = ps
            .as_ref()
            .map(|ps| (ps.grid_column.clone(), ps.grid_row.clone()));
        for c in out {
            match c {
                Child::Inline(i @ InlineItem::Text { .. }) => run.push(i),
                Child::Inline(InlineItem::Atomic(a)) => {
                    let mut node = a.node;
                    node.kind = BoxKind::Block;
                    node.style.display = match node.style.display {
                        Display::InlineFlex => Display::Flex,
                        Display::InlineGrid => Display::Grid,
                        Display::InlineGridLanes => Display::GridLanes,
                        _ => Display::Block,
                    };
                    items.push(node);
                }
                Child::Block(b) => items.push(b),
                // Out of flow: handled above.
                Child::Abs(_) => {}
                Child::Table(mut b, _) => {
                    b.style.display = Display::Block;
                    items.push(b);
                }
                Child::Inline(_) => {}
            }
        }
        let before_flush = items.len();
        flush_anonymous(run, items, style, self.doc);
        // The anonymous item made of the generated text is the pseudo-element's box: it takes
        // its `order` and its grid placement.
        for it in &mut items[before_flush..] {
            it.style.order = ps_order;
            if let Some((column, row)) = &ps_place {
                it.style.grid_column = column.clone();
                it.style.grid_row = row.clone();
            }
        }
    }

    /// One element flex item: its `display` blockified (CSS Display 3 §2.7).
    #[inline(never)]
    fn flex_item(&self, c: NodeId, cs: &SharedStyle, ordinal: i32, depth: usize) -> BoxNode {
        let display = match cs.display {
            Display::Inline | Display::InlineBlock | Display::Ruby => Display::Block,
            Display::InlineFlex => Display::Flex,
            Display::InlineGrid => Display::Grid,
            Display::InlineGridLanes => Display::GridLanes,
            Display::InlineTable => Display::Table,
            d if d.is_ruby_internal() => Display::Block,
            Display::TableRowGroup
            | Display::TableHeaderGroup
            | Display::TableFooterGroup
            | Display::TableRow
            | Display::TableColumnGroup
            | Display::TableColumn
            | Display::TableCell
            | Display::TableCaption => Display::Block,
            d => d,
        };
        let item_style = if display == cs.display {
            boxed_clone(cs)
        } else {
            SharedStyle::derived(cs, derive::DISPLAY | display as u64, |s| {
                let mut s = s.clone();
                s.display = display;
                s
            })
        };
        let marker = cs
            .display
            .is_list_item()
            .then(|| self.marker_for(c, cs, ordinal))
            .flatten();
        let mut b = match self.reused(c, &item_style, depth) {
            Some(b) => b,
            None => self.block(c, &item_style, depth),
        };
        if cs.display.is_list_item() {
            self.attach_marker(&mut b, c, cs, marker);
        }
        b
    }

    /// What marker the list item `el` (style `cs`, counter value `ordinal`) gets, and the style
    /// of its `::marker` if a rule matched it. `content` of `::marker` (CSS Lists 3 §3.1): `none`
    /// is no marker, a string / `counter()` / `counters()` / `attr()` / quotes list is the marker
    /// text as is, `normal` is the marker of `list-style-type`. Evaluated at the list item, before
    /// its children, so counters see the item's own counter properties but not its descendants'.
    #[inline(never)]
    fn marker_for(
        &self,
        el: NodeId,
        cs: &SharedStyle,
        ordinal: i32,
    ) -> Option<(MarkerSpec, Option<SharedStyle>)> {
        let pseudo = crate::zoom::pseudo(self.styles, el, PseudoElement::Marker);
        // Keep the marker style for transitions and computed style. A hidden
        // marker suppresses the default bullet and list image as well as text.
        if pseudo.as_ref().is_some_and(|m| m.display == Display::None) {
            return None;
        }
        let image = pseudo.as_ref().and_then(|m| m.content_image()).or_else(|| {
            pseudo
                .as_ref()
                .is_none_or(|m| m.content.is_none())
                .then_some(cs.list_style_image.as_ref())
                .flatten()
        });
        if let Some(url) = image {
            let mut style = boxed_clone(pseudo.as_ref().unwrap_or(cs));
            style.list_style_image = Some(url.clone());
            return Some((MarkerSpec::Bullet(BulletShape::Disc), Some(style)));
        }
        let Some(ms) = pseudo else {
            return marker_spec(self.styles.counter_styles(), &cs.list_style_type, ordinal)
                .map(|s| (s, None));
        };
        let spec = match ms.content.as_ref() {
            None => marker_spec(self.styles.counter_styles(), &cs.list_style_type, ordinal)?,
            Some(items) if items.is_empty() => return None,
            Some(items) => {
                let element = self.doc.element(el);
                let text = self
                    .counters
                    .borrow_mut()
                    .render(items, &ms.quotes, |n| element.and_then(|e| e.attr(n)));
                if text.is_empty() {
                    // Of several images only the first is shown.
                    let first = items.iter().find_map(|i| match i {
                        lode_css::ContentItem::Image(url) => Some(url),
                        _ => None,
                    })?;
                    let mut style = boxed_clone(&ms);
                    style.list_style_image = Some(first.clone());
                    style.list_style_image_set = None;
                    return Some((MarkerSpec::Bullet(BulletShape::Disc), Some(style)));
                }
                MarkerSpec::Text(text)
            }
        };
        Some((spec, Some(boxed_clone(&ms))))
    }

    /// Gives the list item `b` (element `el`, style `cs`) its marker: an outside marker is
    /// positioned at layout time (`extra`); an inside one becomes text at the start of the
    /// first line (see [`insert_inside_marker`]).
    #[inline(never)]
    fn attach_marker(
        &self,
        b: &mut BoxNode,
        el: NodeId,
        cs: &SharedStyle,
        marker: Option<(MarkerSpec, Option<SharedStyle>)>,
    ) {
        let Some((spec, ms)) = marker else {
            return;
        };
        if let Some(style) = ms.as_ref()
            && let Some(url) = style.list_style_image.as_ref()
            && matches!(spec, MarkerSpec::Bullet(_))
        {
            if cs.list_style_position == ListStylePosition::Inside {
                let item = match (style.content.as_deref(), &style.list_style_image_set) {
                    (Some([item]), _) if style.content_image().is_some() => item.clone(),
                    (_, Some(set)) => lode_css::ContentItem::ImageSet(set.clone()),
                    _ => lode_css::ContentItem::Image(url.clone()),
                };
                let mut image = self.content_image_item(&item, style, self.order(el), 1.0);
                if let InlineItem::Atomic(a) = &mut image {
                    a.wrap = cs.wraps();
                    let gap = LengthPercentageAuto::Px(crate::list::BULLET_GAP);
                    if cs.direction == lode_css::Direction::Rtl {
                        a.node.style.margin.left = gap;
                    } else {
                        a.node.style.margin.right = gap;
                    }
                }
                insert_inside_marker(b, image);
                return;
            }
            b.style.list_style_image = Some(url.clone());
        }
        if cs.list_style_position == ListStylePosition::Outside {
            b.extra = Some(Box::new(BoxExtra::Marker(spec, ms)));
            return;
        }
        // CSS Lists 3 §3.1: the marker string and a space. Bullets are the glyphs of the
        // font (U+2022 / U+25E6 / U+25AA), not the shapes of outside markers.
        let text: Arc<str> = match spec {
            MarkerSpec::Bullet(BulletShape::Disc) => Arc::from("\u{2022} "),
            MarkerSpec::Bullet(BulletShape::Circle) => Arc::from("\u{25E6} "),
            MarkerSpec::Bullet(BulletShape::Square) => Arc::from("\u{25AA} "),
            MarkerSpec::Text(t) => Arc::from(t),
        };
        let item = InlineItem::Text {
            node: el,
            // Not derived: this tells the marker from generated text (`box_reuse`).
            style: boxed_text_style(ms.as_ref().unwrap_or(cs), 1.0),
            generated: Some(text),
            first_line: if ms.is_none() {
                self.first_line_text(el, 1.0)
            } else {
                None
            },
            option_selected: false,
        };
        insert_inside_marker(b, item);
    }

    /// The atomic inline item of an `inline-block` element. Out of line (and
    /// boxed) to keep the recursive frames small.
    #[inline(never)]
    fn atomic(
        &self,
        el: NodeId,
        style: &SharedStyle,
        wrap: bool,
        alpha: f32,
        depth: usize,
    ) -> InlineItem {
        let mut node = self.container(BoxKind::InlineBlock, el, style, depth);
        // The opacity of the inline elements around the box applies to it as a whole.
        set_opacity(&mut node.style, style.opacity.clamp(0.0, 1.0) * alpha);
        InlineItem::Atomic(Box::new(AtomicItem {
            node,
            wrap,
            intrinsic: Cell::new(None),
        }))
    }

    /// Appends the boxes and inline items generated by `parent`'s children.
    fn collect(
        &self,
        parent: NodeId,
        style: &SharedStyle,
        alpha: f32,
        depth: usize,
        out: &mut Vec<Child>,
    ) {
        if depth >= MAX_DEPTH {
            return;
        }
        self.counters.borrow_mut().enter_frame();
        self.generated(parent, PseudoElement::Before, style, alpha, out);
        if self.doc.is_details(parent) {
            // HTML §15.5.4: the summary slot holds the first `summary` child, the content
            // slot (the `<details>` element's `::details-content` pseudo-element) holds
            // every other child. Both are rendered even when closed; the UA style gives
            // the closed content slot `content-visibility: hidden`.
            let summary = self.doc.first_summary(parent);
            if let Some(s) = summary {
                // The styles of the text children, made for the first one: every text
                // child of `parent` gets the same ones, so they share one allocation.
                let mut text = None;
                self.collect_child(parent, style, alpha, depth, s, &mut text, out);
            }
            self.collect_details_content(parent, style, alpha, depth, out);
        } else {
            // The styles of the text children, made for the first one: every text child of
            // `parent` gets the same ones, so they share one allocation.
            let mut text = None;
            for c in self.doc.flat_children(parent) {
                self.collect_child(parent, style, alpha, depth, c, &mut text, out);
            }
        }
        self.generated(parent, PseudoElement::After, style, alpha, out);
        self.counters.borrow_mut().exit_frame();
    }

    /// Appends what one child node `c` of `parent` generates (see [`Builder::collect`]).
    #[allow(clippy::too_many_arguments)]
    fn collect_child(
        &self,
        parent: NodeId,
        style: &SharedStyle,
        alpha: f32,
        depth: usize,
        c: NodeId,
        text: &mut Option<TextStyles>,
        out: &mut Vec<Child>,
    ) {
        match self.doc.data(c) {
            NodeData::Text(_) => self.push_text(c, parent, style, alpha, text, out),
            NodeData::Element(e) => {
                let Some(cs) = crate::zoom::shared(self.styles, c) else {
                    return;
                };
                if !self.generates_boxes(e, &cs) {
                    return;
                }
                self.collect_element(c, &cs, style, parent, alpha, depth, out);
            }
            _ => {}
        }
    }

    /// The boxes of the non-summary children of `host` into `out`.
    fn collect_details_children(
        &self,
        host: NodeId,
        host_style: &SharedStyle,
        alpha: f32,
        depth: usize,
        out: &mut Vec<Child>,
    ) {
        let summary = self.doc.first_summary(host);
        let mut text = None;
        for c in self.doc.flat_children(host) {
            if Some(c) == summary {
                continue;
            }
            self.collect_child(host, host_style, alpha, depth, c, &mut text, out);
        }
    }

    /// The `::details-content` pseudo-element box of `host` in a block context.
    fn collect_details_content(
        &self,
        host: NodeId,
        host_style: &SharedStyle,
        alpha: f32,
        depth: usize,
        out: &mut Vec<Child>,
    ) {
        let Some(ps) = crate::zoom::pseudo(self.styles, host, PseudoElement::DetailsContent) else {
            // Without a computed style (a styled document built without the UA sheet), the
            // non-summary children still render as ordinary blocks.
            self.collect_details_children(host, host_style, alpha, depth, out);
            return;
        };
        let ps: SharedStyle = ps;
        match ps.display {
            Display::None => return,
            Display::Contents => {
                if ps.content_visibility == lode_css::ContentVisibility::Hidden {
                    return;
                }
                self.details_content_counters(&ps);
                let scoped = ps.has_style_containment();
                if scoped {
                    self.counters.borrow_mut().enter_style_scope();
                }
                if depth + 1 < MAX_DEPTH {
                    self.collect_details_children(host, host_style, alpha, depth + 1, out);
                }
                if scoped {
                    self.counters.borrow_mut().exit_style_scope();
                }
                return;
            }
            Display::Inline => {
                if ps.content_visibility == lode_css::ContentVisibility::Hidden {
                    return;
                }
                self.details_content_counters(&ps);
                let scoped = ps.has_style_containment();
                if scoped {
                    self.counters.borrow_mut().enter_style_scope();
                }
                let a = alpha * ps.opacity.clamp(0.0, 1.0);
                let boxed = has_inline_box(&ps);
                if boxed {
                    out.push(Child::Inline(open_item(host, &ps, a, None)));
                }
                if depth + 1 < MAX_DEPTH {
                    self.collect_details_children(host, host_style, a, depth + 1, out);
                }
                if boxed {
                    out.push(Child::Inline(InlineItem::Close));
                }
                if scoped {
                    self.counters.borrow_mut().exit_style_scope();
                }
                return;
            }
            _ => {}
        }
        if depth + 1 >= MAX_DEPTH {
            return;
        }
        self.details_content_counters(&ps);
        let scoped = ps.has_style_containment();
        if scoped {
            self.counters.borrow_mut().enter_style_scope();
        }
        let mut b = self.details_content_box(host, &ps, host_style, depth + 1);
        if scoped {
            self.counters.borrow_mut().exit_style_scope();
        }
        set_opacity(&mut b.style, ps.opacity.clamp(0.0, 1.0) * alpha);
        if is_inline_pseudo_display(ps.display) {
            let wrap = host_style.wraps();
            b.kind = BoxKind::InlineBlock;
            out.push(Child::Inline(InlineItem::Atomic(Box::new(AtomicItem {
                node: b,
                wrap,
                intrinsic: Cell::new(None),
            }))));
        } else if is_out_of_flow(&ps) {
            out.push(Child::Abs(b));
        } else if ps.display.is_table_internal() {
            out.push(Child::Table(b, false));
        } else {
            out.push(Child::Block(b));
        }
    }

    /// Applies the counter properties of a `::details-content` style before its children.
    fn details_content_counters(&self, ps: &SharedStyle) {
        let info = crate::counters::ListInfo {
            item: ps.display.is_list_item(),
            ..Default::default()
        };
        self.counters.borrow_mut().apply(
            &ps.counter_reset,
            &ps.counter_increment,
            &ps.counter_set,
            &info,
        );
    }

    /// The wrapper box of `host`'s `::details-content` pseudo-element with style `ps` (whose
    /// display is neither `none`, `contents` nor `inline`). `depth` is the wrapper's depth.
    fn details_content_box(
        &self,
        host: NodeId,
        ps: &SharedStyle,
        host_style: &SharedStyle,
        depth: usize,
    ) -> BoxNode {
        let order = self.pseudo_order(host, PseudoElement::DetailsContent);
        // `content-visibility: hidden` keeps only the principal box: the closed `details`
        // content slot is a box with no children, so its background, margins and size apply
        // while its descendants generate no boxes (CSS Contain 2 §4.1).
        if ps.content_visibility == lode_css::ContentVisibility::Hidden {
            return BoxNode {
                first_line: None,
                kind: BoxKind::Block,
                node: None,
                order,
                style: boxed_clone(ps),
                content: BoxContent::Blocks(Vec::new()),
                extra: None,
                abs: Vec::new(),
                inline_relative: None,
            };
        }
        let kind = if is_inline_pseudo_display(ps.display) {
            BoxKind::InlineBlock
        } else {
            BoxKind::Block
        };
        match ps.display {
            Display::Flex
            | Display::InlineFlex
            | Display::Grid
            | Display::InlineGrid
            | Display::GridLanes
            | Display::InlineGridLanes => {
                let mut run = Vec::new();
                let mut items = Vec::new();
                let mut abs = Vec::new();
                self.flex_details_children(
                    host, ps, host_style, depth, &mut run, &mut items, &mut abs,
                );
                flush_anonymous(&mut run, &mut items, ps, self.doc);
                reorder_items(&mut items);
                BoxNode {
                    first_line: None,
                    kind,
                    node: None,
                    order,
                    style: boxed_clone(ps),
                    content: BoxContent::Blocks(items),
                    abs,
                    extra: None,
                    inline_relative: None,
                }
            }
            Display::Table | Display::InlineTable => {
                let mut children = Vec::new();
                self.collect_details_children(host, host_style, 1.0, depth, &mut children);
                let (mut boxes, abs) = fix_children(Level::Table, children, ps, self.doc);
                order_table_children(&mut boxes);
                let mut b = BoxNode {
                    first_line: None,
                    kind,
                    node: None,
                    order,
                    style: boxed_clone(ps),
                    content: BoxContent::Blocks(boxes),
                    abs,
                    extra: None,
                    inline_relative: None,
                };
                if ps.border_collapse == BorderCollapse::Collapse {
                    collapse_table(&mut b, self.doc);
                }
                b
            }
            _ => {
                let mut children = Vec::new();
                self.collect_details_children(host, host_style, 1.0, depth, &mut children);
                let (content, abs) = group_from(&mut children, ps, self.doc);
                BoxNode {
                    first_line: None,
                    kind,
                    node: None,
                    order,
                    style: boxed_clone(ps),
                    content,
                    abs,
                    extra: None,
                    inline_relative: None,
                }
            }
        }
    }

    /// Appends the boxes and inline items generated by one element child `c` of `parent`.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn collect_element(
        &self,
        c: NodeId,
        cs: &SharedStyle,
        parent_style: &SharedStyle,
        parent: NodeId,
        alpha: f32,
        depth: usize,
        out: &mut Vec<Child>,
    ) {
        let Some(e) = self.doc.element(c) else {
            return;
        };
        if self.doc.layer(c).is_some() {
            return;
        }
        let svg = e.namespace == lode_dom::Namespace::Svg;
        if svg && svg_never_rendered(&e.name) {
            return;
        }
        let ordinal = self.enter(c, cs);
        let scoped = cs.has_style_containment();
        if scoped {
            self.counters.borrow_mut().enter_style_scope();
        }
        'element: {
            // An SVG text content child (`tspan`, `textPath`) is laid out as inline text content
            // whatever its `display` says, except `none`; `contents` just hoists its children
            // (CSS Display 3 Appendix B.2, SVG 2 §11.3).
            if svg && matches!(e.name.as_str(), "tspan" | "textPath") && cs.display != Display::None
            {
                if cs.display == Display::Contents {
                    self.collect(c, cs, alpha, depth + 1, out);
                    break 'element;
                }
                let a = alpha * cs.opacity.clamp(0.0, 1.0);
                let boxed = has_inline_box(cs);
                if boxed {
                    self.push_open(c, cs, a, out);
                }
                self.collect(c, cs, a, depth + 1, out);
                if boxed {
                    push_close(out);
                }
                break 'element;
            }
            // `<use>` renders the element it references as its shadow content. `display: contents`
            // strips the `use` box and hoists the shadow content (Appendix B.2).
            if svg && e.name == "use" {
                if cs.display == Display::Contents {
                    self.collect_use(c, cs, alpha, depth, out);
                    break 'element;
                }
                let a = alpha * cs.opacity.clamp(0.0, 1.0);
                let boxed = has_inline_box(cs);
                if boxed {
                    self.push_open(c, cs, a, out);
                }
                self.collect_use(c, cs, a, depth, out);
                if boxed {
                    push_close(out);
                }
                break 'element;
            }
            if is_br(e) && self.generates_boxes(e, cs) {
                push_line_break(out, cs);
                break 'element;
            }
            match cs.display {
                Display::None => {}
                // No box: the children (and `::before` / `::after`) are laid out as
                // children of `parent`, with the contents element's inherited style.
                Display::Contents => {
                    if !svg || svg_contents_hoists(&e.name, self.parent_is_svg(parent)) {
                        self.collect(c, cs, alpha, depth + 1, out);
                    }
                }
                // A block-level `grid-lanes` container is a block here: this collects
                // inline content, and the container's own items are its children.
                // A `run-in` box is a block until [`group_from`] decides whether it
                // runs into the block that follows it (CSS Display 3 §5).
                Display::Block | Display::FlowRoot | Display::GridLanes | Display::RunIn => {
                    self.push_block(c, cs, depth + 1, None, alpha, out);
                }
                Display::ListItem | Display::FlowRootListItem => {
                    self.push_block(c, cs, depth + 1, Some(ordinal), alpha, out);
                }
                // A replaced element is an atomic inline.
                Display::Inline
                    if matches!(e.name.as_str(), "img" | "canvas" | "video")
                        || self.replaced_svg(c, e)
                        || (e.namespace == lode_dom::Namespace::Html
                            && matches!(
                                e.name.as_str(),
                                "input" | "textarea" | "select" | "button" | "iframe"
                            )) =>
                {
                    let wrap = parent_style.wraps();
                    self.push_atomic(c, cs, wrap, alpha, depth + 1, out);
                }
                Display::Inline => {
                    let a = alpha * cs.opacity.clamp(0.0, 1.0);
                    let boxed = element_has_box(self.doc, c, cs, parent_style);
                    if boxed {
                        self.push_open(c, cs, a, out);
                    }
                    self.collect(c, cs, a, depth + 1, out);
                    if e.name == "wbr" && e.namespace == lode_dom::Namespace::Html {
                        Self::push_word_break(c, cs, out);
                    }
                    if boxed {
                        push_close(out);
                    }
                }
                Display::Flex | Display::Grid | Display::Table => {
                    self.push_block(c, cs, depth + 1, None, alpha, out);
                }
                Display::TableRowGroup
                | Display::TableHeaderGroup
                | Display::TableFooterGroup
                | Display::TableRow
                | Display::TableCell
                | Display::TableCaption => {
                    self.push_table_part(
                        c,
                        cs,
                        parent_style.display == Display::Inline,
                        depth + 1,
                        out,
                    );
                }
                Display::TableColumn | Display::TableColumnGroup => {
                    self.push_column(c, cs, out);
                }
                Display::InlineBlock
                | Display::InlineFlex
                | Display::InlineGrid
                | Display::InlineGridLanes
                | Display::InlineTable => {
                    let wrap = parent_style.wraps();
                    self.push_atomic(c, cs, wrap, alpha, depth + 1, out);
                }
                Display::Ruby => {
                    let wrap = parent_style.wraps();
                    self.push_ruby(c, cs, wrap, alpha, depth + 1, out);
                }
                Display::RubyBase
                | Display::RubyText
                | Display::RubyBaseContainer
                | Display::RubyTextContainer => {
                    // An internal ruby box outside a ruby container is laid out as an inline box,
                    // like browsers do for a stray `rt` / `rb`.
                    let a = alpha * cs.opacity.clamp(0.0, 1.0);
                    let boxed = has_inline_box(cs);
                    if boxed {
                        self.push_open(c, cs, a, out);
                    }
                    self.collect(c, cs, a, depth + 1, out);
                    if boxed {
                        push_close(out);
                    }
                }
            }
        }
        if scoped {
            self.counters.borrow_mut().exit_style_scope();
        }
    }

    /// See [`push_close`].
    #[inline(never)]
    fn push_word_break(c: NodeId, cs: &SharedStyle, out: &mut Vec<Child>) {
        out.push(Self::word_break(c, cs));
    }

    /// See [`push_close`].
    #[inline(never)]
    fn push_column(&self, c: NodeId, cs: &SharedStyle, out: &mut Vec<Child>) {
        out.push(Child::Table(self.column_box(c, cs), false));
    }

    /// Number of ruby containers around `el`, for `ruby-position: alternate`.
    fn ruby_level(&self, el: NodeId) -> usize {
        self.doc
            .flat_ancestors(el)
            .take(MAX_DEPTH)
            .filter(|&a| {
                self.styles
                    .shared(a)
                    .is_some_and(|s| s.display == Display::Ruby)
            })
            .count()
    }

    /// Collects the children of the ruby container `el` into base and annotation runs and emits
    /// one atomic inline box per base/annotation pair. Each segment contains two synthetic block
    /// children (annotation first for `over`, base first for `under`), laid out by the ordinary
    /// block and vertical code, so the annotation is centred above the base and the line box grows
    /// to fit it.
    #[inline(never)]
    fn push_ruby(
        &self,
        el: NodeId,
        style: &SharedStyle,
        wrap: bool,
        alpha: f32,
        depth: usize,
        out: &mut Vec<Child>,
    ) {
        if depth >= MAX_DEPTH {
            return;
        }
        let mut bases: Vec<RubyPart> = Vec::new();
        let mut anns: Vec<RubyPart> = Vec::new();
        let mut current: Vec<Child> = Vec::new();
        let mut text_styles: Option<TextStyles> = None;
        let collapse_ws =
            style.white_space_collapse == WhiteSpaceCollapse::Collapse && style.wraps();
        for c in self.doc.flat_children(el) {
            match self.doc.data(c) {
                NodeData::Text(t) => {
                    if collapse_ws && t.chars().all(is_collapsible_ws) {
                        continue;
                    }
                    let mut tmp = Vec::new();
                    self.push_text(c, el, style, 1.0, &mut text_styles, &mut tmp);
                    current.extend(tmp);
                }
                NodeData::Element(e) => {
                    let Some(cs) = crate::zoom::shared(self.styles, c) else {
                        continue;
                    };
                    if !self.generates_boxes(e, &cs) {
                        continue;
                    }
                    match cs.display {
                        Display::RubyBase => {
                            self.flush_ruby_base(
                                &mut bases,
                                &mut current,
                                style,
                                None,
                                Default::default(),
                            );
                            let mut tmp = Vec::new();
                            self.enter(c, &cs);
                            self.collect(c, &cs, 1.0, depth + 1, &mut tmp);
                            bases.push(RubyPart {
                                node: Some(c),
                                order: self.order(c),
                                style: boxed_clone(&cs),
                                children: tmp,
                            });
                            text_styles = None;
                        }
                        Display::RubyBaseContainer => {
                            self.flush_ruby_base(
                                &mut bases,
                                &mut current,
                                style,
                                None,
                                Default::default(),
                            );
                            self.enter(c, &cs);
                            let mut base_style = boxed_clone(&cs);
                            let mut base_text: Option<TextStyles> = None;
                            for ch in self.doc.flat_children(c) {
                                match self.doc.data(ch) {
                                    NodeData::Text(t) => {
                                        if collapse_ws && t.chars().all(is_collapsible_ws) {
                                            continue;
                                        }
                                        let mut tmp = Vec::new();
                                        self.push_text(
                                            ch,
                                            c,
                                            &base_style,
                                            1.0,
                                            &mut base_text,
                                            &mut tmp,
                                        );
                                        current.extend(tmp);
                                    }
                                    NodeData::Element(ce) => {
                                        let Some(ccs) = crate::zoom::shared(self.styles, ch) else {
                                            continue;
                                        };
                                        if !self.generates_boxes(ce, &ccs) {
                                            continue;
                                        }
                                        if ccs.display == Display::RubyBase {
                                            self.flush_ruby_base(
                                                &mut bases,
                                                &mut current,
                                                &base_style,
                                                None,
                                                Default::default(),
                                            );
                                            let mut tmp = Vec::new();
                                            self.enter(ch, &ccs);
                                            self.collect(ch, &ccs, 1.0, depth + 1, &mut tmp);
                                            bases.push(RubyPart {
                                                node: Some(ch),
                                                order: self.order(ch),
                                                style: boxed_clone(&ccs),
                                                children: tmp,
                                            });
                                        } else {
                                            let mut tmp = Vec::new();
                                            self.collect_element(
                                                ch,
                                                &ccs,
                                                &base_style,
                                                c,
                                                1.0,
                                                depth + 1,
                                                &mut tmp,
                                            );
                                            current.extend(tmp);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            self.flush_ruby_base(
                                &mut bases,
                                &mut current,
                                &base_style,
                                None,
                                Default::default(),
                            );
                            let _ = &mut base_style;
                            text_styles = None;
                        }
                        Display::RubyText => {
                            self.flush_ruby_base(
                                &mut bases,
                                &mut current,
                                style,
                                None,
                                Default::default(),
                            );
                            let mut tmp = Vec::new();
                            self.enter(c, &cs);
                            self.collect(c, &cs, 1.0, depth + 1, &mut tmp);
                            anns.push(RubyPart {
                                node: Some(c),
                                order: self.order(c),
                                style: boxed_clone(&cs),
                                children: tmp,
                            });
                            text_styles = None;
                        }
                        Display::RubyTextContainer => {
                            self.flush_ruby_base(
                                &mut bases,
                                &mut current,
                                style,
                                None,
                                Default::default(),
                            );
                            self.enter(c, &cs);
                            let mut pending: Vec<Child> = Vec::new();
                            let mut pending_text: Option<TextStyles> = None;
                            for ch in self.doc.flat_children(c) {
                                match self.doc.data(ch) {
                                    NodeData::Text(t) => {
                                        if collapse_ws && t.chars().all(is_collapsible_ws) {
                                            continue;
                                        }
                                        let mut tmp = Vec::new();
                                        self.push_text(
                                            ch,
                                            c,
                                            &cs,
                                            1.0,
                                            &mut pending_text,
                                            &mut tmp,
                                        );
                                        pending.extend(tmp);
                                    }
                                    NodeData::Element(ce) => {
                                        let Some(ccs) = crate::zoom::shared(self.styles, ch) else {
                                            continue;
                                        };
                                        if !self.generates_boxes(ce, &ccs) {
                                            continue;
                                        }
                                        if ccs.display == Display::RubyText {
                                            if !pending.is_empty() {
                                                anns.push(RubyPart {
                                                    node: None,
                                                    order: Default::default(),
                                                    style: boxed_clone(&cs),
                                                    children: std::mem::take(&mut pending),
                                                });
                                                pending_text = None;
                                            }
                                            let mut tmp = Vec::new();
                                            self.enter(ch, &ccs);
                                            self.collect(ch, &ccs, 1.0, depth + 1, &mut tmp);
                                            anns.push(RubyPart {
                                                node: Some(ch),
                                                order: self.order(ch),
                                                style: boxed_clone(&ccs),
                                                children: tmp,
                                            });
                                        } else {
                                            let mut tmp = Vec::new();
                                            self.collect_element(
                                                ch,
                                                &ccs,
                                                &cs,
                                                c,
                                                1.0,
                                                depth + 1,
                                                &mut tmp,
                                            );
                                            pending.extend(tmp);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            if !pending.is_empty() {
                                anns.push(RubyPart {
                                    node: None,
                                    order: Default::default(),
                                    style: boxed_clone(&cs),
                                    children: pending,
                                });
                            }
                            text_styles = None;
                        }
                        _ => {
                            let mut tmp = Vec::new();
                            self.collect_element(c, &cs, style, el, 1.0, depth + 1, &mut tmp);
                            current.extend(tmp);
                        }
                    }
                }
                _ => {}
            }
        }
        self.flush_ruby_base(&mut bases, &mut current, style, None, Default::default());
        if bases.is_empty() && anns.is_empty() {
            return;
        }
        if bases.is_empty() {
            let n = anns.len();
            for _ in 0..n {
                bases.push(RubyPart {
                    node: None,
                    order: Default::default(),
                    style: boxed_clone(style),
                    children: Vec::new(),
                });
            }
        }
        let n = bases.len().max(anns.len());
        let mut bases: Vec<Option<RubyPart>> = bases.into_iter().map(Some).collect();
        let mut anns: Vec<Option<RubyPart>> = anns.into_iter().map(Some).collect();
        let position = match style.ruby_position {
            RubyPosition::Over | RubyPosition::InterCharacter => RubyPosition::Over,
            RubyPosition::Under => RubyPosition::Under,
            RubyPosition::Alternate => {
                if self.ruby_level(el) % 2 == 1 {
                    RubyPosition::Under
                } else {
                    RubyPosition::Over
                }
            }
        };
        for i in 0..n {
            let base = bases.get_mut(i).and_then(Option::take).unwrap_or(RubyPart {
                node: None,
                order: Default::default(),
                style: boxed_clone(style),
                children: Vec::new(),
            });
            let ann = anns.get_mut(i).and_then(Option::take);
            self.push_ruby_segment(el, style, base, ann, position, wrap, alpha, out);
        }
    }

    /// Appends `current` to `bases` when it is not empty.
    #[allow(clippy::too_many_arguments)]
    fn flush_ruby_base(
        &self,
        bases: &mut Vec<RubyPart>,
        current: &mut Vec<Child>,
        style: &SharedStyle,
        node: Option<NodeId>,
        order: crate::BoxOrder,
    ) {
        if !current.is_empty() {
            bases.push(RubyPart {
                node,
                order,
                style: boxed_clone(style),
                children: std::mem::take(current),
            });
        }
    }

    /// One base/annotation segment as an atomic inline box: two block children (annotation and
    /// base), annotation first for `over`, base first for `under`.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn push_ruby_segment(
        &self,
        el: NodeId,
        style: &SharedStyle,
        base: RubyPart,
        ann: Option<RubyPart>,
        position: RubyPosition,
        wrap: bool,
        alpha: f32,
        out: &mut Vec<Child>,
    ) {
        let mut outer = boxed_clone(style);
        // The segment is an anonymous box, not the ruby element's principal box: containment
        // does not apply to ruby boxes (CSS Containment 2 §3), so it must not leak into the
        // synthetic boxes cloned from their styles.
        outer.contain = lode_css::Contain::NONE;
        outer.container_type = lode_css::ContainerType::Normal;
        outer.display = Display::InlineBlock;
        outer.width = LengthPercentageAuto::Auto;
        outer.height = LengthPercentageAuto::Auto;
        outer.min_width = LengthPercentageAuto::Auto;
        outer.max_width = LengthPercentageAuto::Auto;
        outer.min_height = LengthPercentageAuto::Auto;
        outer.max_height = LengthPercentageAuto::Auto;
        outer.box_sizing = lode_css::BoxSizing::ContentBox;
        outer.margin = lode_css::Edges::all(LengthPercentageAuto::Px(0.0));
        outer.padding = lode_css::Edges::all(LengthPercentage::Px(0.0));
        outer.border_width = lode_css::Edges::all(0.0);
        outer.position = Position::Static;
        outer.float = lode_css::Float::None;
        outer.opacity = style.opacity.clamp(0.0, 1.0) * alpha;

        let base_box = self.ruby_box(base, TextAlign::Start);
        let ann_box = ann.map(|a| self.ruby_box(a, TextAlign::Start));
        let (children, annotation) = match ann_box {
            Some(a) if position == RubyPosition::Under => (vec![base_box, a], 1),
            Some(a) => (vec![a, base_box], 0),
            None => (vec![base_box], 0),
        };
        let extra = Some(Box::new(BoxExtra::Ruby {
            annotation,
            align: style.ruby_align,
        }));
        let node = Some(el);
        let order = self.order(el);
        let node = BoxNode {
            kind: BoxKind::InlineBlock,
            node,
            order,
            style: outer,
            content: BoxContent::Blocks(children),
            extra,
            abs: Vec::new(),
            first_line: None,
            inline_relative: None,
        };
        out.push(Child::Inline(InlineItem::Atomic(Box::new(AtomicItem {
            node,
            wrap,
            intrinsic: Cell::new(None),
        }))));
    }

    /// A synthetic block box for one ruby base or annotation.
    fn ruby_box(&self, part: RubyPart, text_align: TextAlign) -> BoxNode {
        let mut s = boxed_clone(&part.style);
        s.contain = lode_css::Contain::NONE;
        s.container_type = lode_css::ContainerType::Normal;
        s.display = Display::Block;
        s.width = LengthPercentageAuto::Auto;
        s.height = LengthPercentageAuto::Auto;
        s.min_width = LengthPercentageAuto::Auto;
        s.max_width = LengthPercentageAuto::Auto;
        s.min_height = LengthPercentageAuto::Auto;
        s.max_height = LengthPercentageAuto::Auto;
        s.box_sizing = lode_css::BoxSizing::ContentBox;
        s.margin = lode_css::Edges::all(LengthPercentageAuto::Px(0.0));
        s.padding = lode_css::Edges::all(LengthPercentage::Px(0.0));
        s.border_width = lode_css::Edges::all(0.0);
        s.position = Position::Static;
        s.float = lode_css::Float::None;
        s.text_align = text_align;
        if part.node.is_none() {
            s.opacity = 1.0;
            s.background_color = lode_css::Color::TRANSPARENT;
            s.background_image = Vec::new();
        }
        let mut children = part.children;
        let (content, abs) = group_from(&mut children, &s, self.doc);
        BoxNode {
            kind: BoxKind::Block,
            node: part.node,
            order: part.order,
            style: s,
            content,
            extra: None,
            abs,
            first_line: None,
            inline_relative: None,
        }
    }

    /// A local use can name an HTML box outside the image. Keep the existing
    /// bounded layout path for those references, which have no representation
    /// in an isolated SVG image. Reuse the same first-id index as collect_use.
    fn replaced_svg(&self, root: NodeId, e: &lode_dom::ElementData) -> bool {
        if e.namespace != lode_dom::Namespace::Svg || e.name != "svg" {
            return false;
        }
        let html_use = self.doc.flat_children(root).any(|n| {
            let Some(child) = self.doc.element(n) else {
                return false;
            };
            child.name == "use"
                && child.namespace == lode_dom::Namespace::Svg
                && child
                    .attr("href")
                    .or_else(|| child.attr("xlink:href"))
                    .and_then(|href| href.strip_prefix('#'))
                    .filter(|id| !id.is_empty())
                    .and_then(|id| self.element_by_id(n, id))
                    .is_some_and(|id| self.doc.namespace(id) == lode_dom::Namespace::Html)
        });
        !html_use
            || self.doc.descendants(root).any(|n| {
                self.doc.element(n).is_some_and(|e| {
                    e.namespace == lode_dom::Namespace::Svg
                        && matches!(
                            e.name.as_str(),
                            "circle"
                                | "ellipse"
                                | "line"
                                | "path"
                                | "polygon"
                                | "polyline"
                                | "rect"
                                | "text"
                        )
                })
            })
    }

    /// Whether `node` is in the SVG namespace (the parent of an element in a text content or
    /// shadow tree).
    fn parent_is_svg(&self, node: NodeId) -> bool {
        self.doc.namespace(node) == lode_dom::Namespace::Svg
    }

    /// The shadow content of an SVG `<use>` element `c`: the element its `href` (or
    /// `xlink:href`) names, rendered in place of the `use`'s children. At most
    /// [`MAX_USE_EXPANSIONS`] references are followed per box generation, and a reference to an
    /// ancestor of the `use` (or to the `use` itself) is ignored, so a self-referential SVG
    /// cannot recurse or blow up.
    #[inline(never)]
    fn collect_use(
        &self,
        c: NodeId,
        _cs: &SharedStyle,
        alpha: f32,
        depth: usize,
        out: &mut Vec<Child>,
    ) {
        if depth >= MAX_DEPTH || self.use_budget.get() == 0 {
            return;
        }
        let Some(href) = self
            .doc
            .element(c)
            .and_then(|e| e.attr("href").or_else(|| e.attr("xlink:href")))
        else {
            return;
        };
        let Some(id) = href.strip_prefix('#') else {
            return;
        };
        if id.is_empty() {
            return;
        }
        let Some(target) = self.element_by_id(c, id) else {
            return;
        };
        // An element cannot be its own shadow tree, and a reference to an ancestor would
        // expand the tree into itself.
        if target == c || self.doc.flat_ancestors(c).any(|a| a == target) {
            return;
        }
        let Some(tcs) = crate::zoom::shared(self.styles, target) else {
            return;
        };
        let Some(te) = self.doc.element(target) else {
            return;
        };
        if !self.generates_boxes(te, &tcs) {
            return;
        }
        self.use_budget.set(self.use_budget.get() - 1);
        self.collect_element(target, &tcs, _cs, c, alpha, depth + 1, out);
    }

    /// The first element in tree order whose `id` is `id` in the tree of `from` (the document or
    /// a shadow tree), as a walk over that tree would find it. The walk is done once per box generation (see [`Builder::ids`]): every
    /// `<use>` costs a lookup, also one whose reference is dangling or not followed, which
    /// does not spend the [`MAX_USE_EXPANSIONS`] budget.
    fn element_by_id(&self, from: NodeId, id: &str) -> Option<NodeId> {
        let tree = |n| {
            if self.doc.has_shadow_roots() {
                self.doc.tree_root(n)
            } else {
                self.doc.root()
            }
        };
        self.ids
            .get_or_init(|| {
                let mut ids = HashMap::new();
                for n in self.doc.descendants(self.doc.root()) {
                    if let Some(id) = self.doc.element(n).and_then(|e| e.id()) {
                        ids.entry((tree(n), id)).or_insert(n);
                    }
                }
                ids
            })
            .get(&(tree(from), id))
            .copied()
    }

    /// The `collect` arms below are out of line: the boxes they build would otherwise all be
    /// part of the frame of `collect`, which is on the stack once per nesting level.
    ///
    /// `text` holds the styles of the text children of `parent` once the first is pushed.
    #[inline(never)]
    fn push_text(
        &self,
        node: NodeId,
        parent: NodeId,
        style: &SharedStyle,
        alpha: f32,
        text: &mut Option<TextStyles>,
        out: &mut Vec<Child>,
    ) {
        let (style, first_line) = text
            .get_or_insert_with(|| {
                // The text of a cached block: its item style is the one the cache holds, which
                // equals a new derivation (same parent allocation and opacity) without building
                // one.
                let cached = self
                    .blocks
                    .and_then(|b| b.borrow().text_style(parent, node, style, alpha));
                debug_assert!(
                    cached
                        .as_ref()
                        .is_none_or(|c| equal_or_nan(c, &text_style(style, alpha)))
                );
                (
                    cached.unwrap_or_else(|| shared_text_style(style, alpha)),
                    self.first_line_text(parent, alpha),
                )
            })
            .clone();
        out.push(Child::Inline(InlineItem::Text {
            node,
            style,
            generated: None,
            first_line,
            option_selected: false,
        }));
    }

    /// A block-level child; `ordinal` is `Some` for a list item (which gets its marker).
    #[inline(never)]
    fn push_block(
        &self,
        c: NodeId,
        cs: &SharedStyle,
        depth: usize,
        ordinal: Option<i32>,
        alpha: f32,
        out: &mut Vec<Child>,
    ) {
        let marker = ordinal.map(|o| self.marker_for(c, cs, o));
        let mut b = match self.reused(c, cs, depth) {
            Some(b) => b,
            None => self.block(c, cs, depth),
        };
        // The opacity of the inline elements around the block applies to the block and
        // everything in it as one group (CSS 2.1 Appendix E; WPT
        // `opacity-affects-block-in-inline`). The inline elements' own fragments carry the same
        // product as their per-fragment opacity.
        let opacity = b.style.opacity.clamp(0.0, 1.0) * alpha;
        set_opacity(&mut b.style, opacity);
        if let Some(marker) = marker
            && cs.content_visibility != lode_css::ContentVisibility::Hidden
        {
            self.attach_marker(&mut b, c, cs, marker);
        }
        out.push(if is_out_of_flow(cs) {
            Child::Abs(b)
        } else {
            Child::Block(b)
        });
    }

    /// The kept box of the plain block `c` (a block of inline content, or a container with its
    /// subtree) when [`Builder::block`] would generate the same box now (see
    /// [`crate::box_reuse`]), with the tree-order keys of its subtree set. A kept container that
    /// fails its check is split: its child boxes go back to the store, to be checked on their
    /// own.
    #[inline(never)]
    fn reused(&self, c: NodeId, cs: &SharedStyle, depth: usize) -> Option<BoxNode> {
        let kept = self.kept?;
        if depth >= MAX_DEPTH
            || !(matches!(cs.display, Display::Block | Display::FlowRoot)
                || cs.display.is_list_item())
            || self.checks_left.get() == 0
        {
            return None;
        }
        let mut b = kept.borrow_mut().take(c)?;
        #[cfg(debug_assertions)]
        let before = self.counters.borrow().clone();
        match self.check_kept(c, cs, depth, &mut b) {
            Ok(n) => {
                self.render_state.set(None);
                if self.saved_counters.borrow().is_some() {
                    *self.saved_counters.borrow_mut() = None;
                    // The frame of the root's children, which generating it leaves after its
                    // `::after`.
                    if self.root_frame.replace(false) {
                        self.counters.borrow_mut().exit_frame();
                    }
                }
                kept.borrow_mut().hits += n;
                // The box generated again must be the reused box, and generating it must leave
                // the counter and quote state the check left (the state after the check is put
                // back either way, so that a difference shows in the layout too). The subtree's
                // elements are not in the store on their own, so nothing else changes.
                #[cfg(debug_assertions)]
                {
                    let checked = self.counters.replace(before);
                    let fresh = self.block(c, cs, depth);
                    let after = self.counters.replace(checked);
                    debug_assert!(
                        crate::box_reuse::same_box(&b, &fresh),
                        "the reused box of {c:?} differs from the box generated again"
                    );
                    debug_assert!(
                        self.counters.borrow().same_state(&after),
                        "generating the reused box of {c:?} again changes the counters otherwise"
                    );
                }
                Some(b)
            }
            Err(failed) => {
                // The check computes generated text, which changes the quote depth and the
                // computed text budget as generating the box does: put back when the check
                // fails (the box is then generated, which changes them again).
                // So are the counters a pseudo-element's counter properties changed (and the frame
                // the check entered).
                if let Some(saved) = self.saved_counters.borrow_mut().take() {
                    self.root_frame.set(false);
                    *self.counters.borrow_mut() = saved;
                }
                if let Some(state) = self.render_state.take() {
                    self.counters.borrow_mut().set_render_state(state);
                }
                // The elements from a child of `c` down to the one that failed: their boxes
                // matched the document, so they are the boxes' path too.
                let mut path: Vec<NodeId> = std::iter::once(failed)
                    .chain(self.doc.flat_ancestors(failed))
                    .take_while(|&a| a != c)
                    .collect();
                path.reverse();
                kept.borrow_mut().split(b, &path);
                None
            }
        }
    }

    /// Checks the kept box `b` of `c` (with style `cs`, at `depth`) and its subtree against what
    /// box generation would make now, setting their tree-order keys: the number of boxes, or the
    /// element whose check failed (see [`crate::box_reuse`]). Iterative.
    fn check_kept(
        &self,
        c: NodeId,
        cs: &SharedStyle,
        depth: usize,
        b: &mut BoxNode,
    ) -> Result<u64, NodeId> {
        self.kept_root.set(Some(c));
        if let BoxContent::Blocks(children) = &mut b.content
            && children.iter().any(crate::box_reuse::ordered_child)
        {
            if b.node != Some(c)
                || !SharedStyle::ptr_eq(&b.style, cs)
                || !self.plain_block(c, cs, true)
                || cs.content_visibility == lode_css::ContentVisibility::Hidden
            {
                return Err(c);
            }
            b.order = self.order(c);
            return self.check_ordered(c, cs, depth, children);
        }
        self.check_plain(c, cs, depth, b)
    }

    /// Keep a block sequence as a unit. Replay only the order-sensitive work
    /// in collect: generated edges, counter updates and markers. Descendant
    /// checks may not change counters. On a miss reused() restores the frame.
    #[inline(never)]
    fn check_ordered(
        &self,
        c: NodeId,
        cs: &SharedStyle,
        depth: usize,
        children: &mut [BoxNode],
    ) -> Result<u64, NodeId> {
        let left = self.checks_left.get();
        if left <= children.len() {
            return Err(c);
        }
        self.checks_left.set(left - 1 - children.len());
        *self.saved_counters.borrow_mut() = Some(self.counters.borrow().clone());
        self.counters.borrow_mut().enter_frame();
        self.root_frame.set(true);
        let mut boxes = children.iter_mut();
        let mut n = 1;
        let edge = |which, boxes: &mut std::slice::IterMut<'_, BoxNode>| {
            let mut out = Vec::new();
            self.generated(c, which, cs, 1.0, &mut out);
            if out.is_empty() {
                return Ok(0);
            }
            let Some(Child::Block(fresh)) = out.pop() else {
                return Err(c);
            };
            let old = boxes.next().ok_or(c)?;
            if !out.is_empty() || old.node.is_some() || !fresh.abs.is_empty() {
                return Err(c);
            }
            *old = fresh;
            Ok(1)
        };
        n += edge(PseudoElement::Before, &mut boxes)?;
        for el in self.doc.flat_children(c) {
            match self.doc.data(el) {
                NodeData::Text(t) => {
                    if !(cs.white_space_collapse == WhiteSpaceCollapse::Collapse
                        && cs.wraps()
                        && t.chars().all(is_collapsible_ws))
                    {
                        return Err(c);
                    }
                }
                NodeData::Element(e) => {
                    let Some(style) = crate::zoom::shared(self.styles, el) else {
                        continue;
                    };
                    if !self.generates_boxes(e, &style) || self.doc.layer(el).is_some() {
                        continue;
                    }
                    let b = boxes.next().ok_or(c)?;
                    if b.node != Some(el)
                        || b.kind != BoxKind::Block
                        || is_out_of_flow(&style)
                        || style.display == Display::InlineBlock
                        || style.content_visibility == lode_css::ContentVisibility::Hidden
                        || style.has_style_containment()
                        || !SharedStyle::ptr_eq(&style, &b.style)
                    {
                        return Err(c);
                    }
                    let ordinal = self.enter(el, &style);
                    let marker = if style.display.is_list_item() {
                        crate::box_reuse::strip_marker(b);
                        self.marker_for(el, &style, ordinal)
                    } else {
                        None
                    };
                    n += self.check_plain(el, &style, depth + 1, b).map_err(|_| c)?;
                    if style.display.is_list_item() {
                        self.attach_marker(b, el, &style, marker);
                    }
                }
                _ => {}
            }
        }
        n += edge(PseudoElement::After, &mut boxes)?;
        if boxes.next().is_some() {
            return Err(c);
        }
        Ok(n)
    }

    fn check_plain(
        &self,
        c: NodeId,
        cs: &SharedStyle,
        depth: usize,
        b: &mut BoxNode,
    ) -> Result<u64, NodeId> {
        let mut n = 0u64;
        // About a nesting level's children: growing from a few slots was a tenth of the cost.
        let mut stack = Vec::with_capacity(32);
        // The inline elements around the walk of an inline block's items (see
        // `same_inline_content`), one list for all the blocks of the subtree.
        let mut open = Vec::new();
        stack.push((c, cs, depth, b));
        while let Some((el, cs, depth, b)) = stack.pop() {
            let left = self.checks_left.get();
            self.checks_left.set(left.saturating_sub(1));
            if left == 0
                || depth >= MAX_DEPTH
                || b.node != Some(el)
                || !SharedStyle::ptr_eq(&b.style, cs)
                || (b.kind == BoxKind::InlineBlock) != (cs.display == Display::InlineBlock)
                || !self.plain_block(el, cs, el == c)
            {
                return Err(el);
            }
            b.order = self.order(el);
            n += 1;
            if matches!(b.content, BoxContent::Inline(_)) {
                if !self.same_inline_content(el, cs, depth, b, &mut open, &mut stack) {
                    return Err(el);
                }
                continue;
            }
            let BoxContent::Blocks(children) = &mut b.content else {
                continue;
            };
            // The child boxes are, in order, the boxes of the element children that are blocks,
            // and between them an anonymous block for each run of inline content (text, inline
            // elements) that is not blank. A run without an anonymous block must be only
            // collapsible white space (which generates nothing between blocks).
            let mut boxes = children.iter_mut().peekable();
            let mut kids = self.doc.flat_children(el);
            let mut any = false;
            // The style of an anonymous block in `el`, made for the first one.
            let mut anonymous: Option<ComputedStyle> = None;
            // Whether the next run is the first, which starts with the container's `::before`
            // (the last run, which reaches the end of its children, ends with its `::after`).
            let mut first = true;
            loop {
                let next = match boxes.next_if(|cb| cb.kind == BoxKind::AnonymousBlock) {
                    Some(ab) => {
                        let left = self.checks_left.get();
                        self.checks_left.set(left.saturating_sub(1));
                        let style = anonymous.get_or_insert_with(|| anonymous_style(cs));
                        if left == 0
                            || ab.node.is_some()
                            || ab.extra.is_some()
                            || !ab.abs.is_empty()
                            || ab.first_line.is_some()
                            || ab.inline_relative.is_some()
                            || *ab.style != *style
                        {
                            return Err(el);
                        }
                        n += 1;
                        let BoxContent::Inline(items) = &mut ab.content else {
                            return Err(el);
                        };
                        // `group_from` makes no anonymous block of a blank run. Generated text
                        // that is computed again may be blank now: a run that is blank but for
                        // it needs some of it not to be blank with its new text (the other
                        // items are those generation makes now, so they are blank there too).
                        let computed_only = items
                            .iter()
                            .all(|i| blank_item(i, self.doc) || dynamic_generated(i));
                        let Some((next, rest, computed)) = self.same_inline_run(
                            el, cs, depth, items, kids, first, &mut open, &mut stack,
                        ) else {
                            return Err(el);
                        };
                        if computed_only && !computed {
                            return Err(el);
                        }
                        kids = rest;
                        next
                    }
                    None => {
                        // A run without an anonymous block is blank: the container's own
                        // `::before` (at the first run) and `::after` (at the last) generate
                        // nothing now either.
                        if first && !self.generates_nothing(el, PseudoElement::Before) {
                            return Err(el);
                        }
                        let next = self.blank_run(cs, &mut kids).map_err(|()| el)?;
                        if next.is_none() && !self.generates_nothing(el, PseudoElement::After) {
                            return Err(el);
                        }
                        next
                    }
                };
                first = false;
                let Some((ch, ccs)) = next else { break };
                match boxes.next() {
                    Some(cb) if cb.kind != BoxKind::AnonymousBlock => {
                        stack.push((ch, ccs, depth + 1, cb));
                    }
                    _ => return Err(el),
                }
                any = true;
            }
            if !any || boxes.next().is_some() {
                return Err(el);
            }
        }
        Ok(n)
    }

    /// Walks the children `kids` of a plain container (with style `cs`) up to its next
    /// child that is a block (returned with its style, `None` at the end) when the children
    /// before it are all text of collapsible white space that `el`'s style collapses and wraps
    /// (which generates nothing between blocks) or elements that generate no box.
    // Inlined: it runs once per block child of a kept container.
    #[inline(always)]
    fn blank_run<'s>(
        &'s self,
        cs: &SharedStyle,
        kids: &mut lode_dom::FlatChildren<'s>,
    ) -> Result<Option<(NodeId, &'s SharedStyle)>, ()> {
        for ch in kids.by_ref() {
            match self.doc.data(ch) {
                NodeData::Text(t) => {
                    if !(cs.white_space_collapse == WhiteSpaceCollapse::Collapse
                        && cs.wraps()
                        && t.chars().all(is_collapsible_ws))
                    {
                        return Err(());
                    }
                }
                NodeData::Element(e) => {
                    let Some(ccs) = self.styles.shared(ch) else {
                        continue;
                    };
                    if !self.generates_boxes(e, ccs) {
                        continue;
                    }
                    if matches!(ccs.display, Display::Block | Display::FlowRoot) {
                        return Ok(Some((ch, ccs)));
                    }
                    return Err(());
                }
                _ => {}
            }
        }
        Ok(None)
    }

    /// Whether the inline items of the kept box `b` of the plain block `el` (with style `cs`, at
    /// `depth`) are the items [`Builder::collect`] would push for `el`'s children now, item for
    /// item and field for field: the text items of its text children and of the text children of
    /// its plain inline descendants (see [`Builder::plain_inline`]) in tree order, each with the
    /// style derived from its parent's style allocation with the opacity of the inline elements
    /// around it and no generated text or first-line style, and an `Open` and a `Close` item
    /// around the content of exactly those inline elements that get an inline box now (with their
    /// style allocation and opacity, no first-line style, not a marker), and a line break for each
    /// `<br>` that generates only that (see [`plain_br`]). Elements that generate no box are
    /// skipped, as box generation skips them. Every inline element visited is one check
    /// of [`crate::box_reuse::MAX_CHECKS`], so the walk is bounded however many empty inline
    /// elements the block holds. Iterative.
    fn same_inline_content<'s, 'b>(
        &'s self,
        el: NodeId,
        cs: &'s SharedStyle,
        depth: usize,
        b: &'b mut BoxNode,
        open: &mut Vec<InlineFrame<'s>>,
        atomics: &mut Vec<KeptCheck<'s, 'b>>,
    ) -> bool {
        let BoxContent::Inline(items) = &mut b.content else {
            return false;
        };
        matches!(
            self.same_inline_run(
                el,
                cs,
                depth,
                items,
                self.doc.flat_children(el),
                true,
                open,
                atomics
            ),
            Some((None, ..))
        )
    }

    /// [`Builder::same_inline_content`] for the items `items` of the run of inline content of
    /// `el` that starts at its children `kids`: the run ends at the end of the children or at a
    /// child of `el` that is a block (an element that generates boxes, with `display: block` or
    /// `flow-root`). `None` when the items differ, else the block that ends the run (with its
    /// style), the children after it and whether the walk computed generated text that is not
    /// blank ([`blank_item`]) with its new text. The run starts with the items of `el`'s
    /// `::before` when it is the `first` (a container's later runs do not), and ends with those
    /// of its `::after` when it reaches the end of the children.
    // Inlined into its two callers: a call of its own cost about 35 instructions per block
    // (argument and register moves), a sixth of the walk of a short paragraph.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    #[inline(always)]
    fn same_inline_run<'s, 'b>(
        &'s self,
        el: NodeId,
        cs: &'s SharedStyle,
        depth: usize,
        items: &'b mut [InlineItem],
        kids: lode_dom::FlatChildren<'s>,
        first: bool,
        open: &mut Vec<InlineFrame<'s>>,
        atomics: &mut Vec<KeptCheck<'s, 'b>>,
    ) -> Option<(
        Option<(NodeId, &'s SharedStyle)>,
        lode_dom::FlatChildren<'s>,
        bool,
    )> {
        open.clear();
        let mut items = items.iter_mut();
        let mut computed = false;
        // The element whose children are walked: (element, style, the opacity of the inline
        // elements around its text, the depth `collect` gets for it, its children not yet
        // walked, whether it has an inline box). A block's text has opacity 1 and no box.
        let mut cur = (el, cs, 1.0f32, depth, kids, false, false);
        // Whether the next items are those of the `::before` or `::after` of an element (see
        // `generated_text`). The lookup is inline: most elements have none.
        macro_rules! same_generated {
            ($el:expr, $which:expr, $alpha:expr, $frame:expr) => {
                if let Some(ps) = self.styles.pseudo_shared($el, $which) {
                    let boxed = ps.content.is_some() && ps.display == Display::Inline && has_inline_box(ps);
                    if boxed && !matches!(items.next(), Some(InlineItem::Open(o))
                        if o.node == $el && SharedStyle::ptr_eq(&o.style, ps)
                        && o.alpha.to_bits() == ($alpha * ps.opacity.clamp(0.0, 1.0)).to_bits()
                        && o.first_line.is_none() && o.abs.is_none()) {
                        return None;
                    }
                    let matched = match self.generated_text($el, $which, ps, $alpha, &mut $frame) {
                        None => false,
                        Some(None) => true,
                        Some(Some((text, a))) => match items.next() {
                            Some(it) => {
                                let same = same_generated_item(Some(&mut *it), $el, ps, &text, a);
                                computed |= same && !blank_item(it, self.doc);
                                same
                            }
                            None => false,
                        },
                    };
                    matched && (!boxed || matches!(items.next(), Some(InlineItem::Close)))
                } else {
                    true
                }
            };
        }
        // A container's `::before` is the start of its first run.
        if first && !same_generated!(el, PseudoElement::Before, 1.0, cur.6) {
            return None;
        }
        // `open` holds the inline elements around `cur` (allocated once per kept subtree).
        loop {
            let Some(ch) = cur.4.next() else {
                if !same_generated!(cur.0, PseudoElement::After, cur.2, cur.6)
                    || (cur.5 && !matches!(items.next(), Some(InlineItem::Close)))
                {
                    return None;
                }
                if cur.6 {
                    self.counters.borrow_mut().exit_frame();
                }
                match open.pop() {
                    Some(up) => cur = up,
                    None => break,
                }
                continue;
            };
            match self.doc.data(ch) {
                NodeData::Text(_) => match items.next() {
                    Some(InlineItem::Text {
                        node,
                        style,
                        generated: None,
                        first_line: None,
                        ..
                    }) if *node == ch
                        && style.opacity.to_bits() == cur.2.to_bits()
                        && style
                            .origin()
                            .is_some_and(|o| SharedStyle::ptr_eq(o, cur.1)) => {}
                    _ => return None,
                },
                NodeData::Element(e) => {
                    let Some(ccs) = self.styles.shared(ch) else {
                        continue;
                    };
                    if !self.generates_boxes(e, ccs) {
                        continue;
                    }
                    if plain_br(e, ccs) {
                        // `collect_element` pushes a line break and nothing else: no
                        // `::before` or `::after`, no children, no counter change, whatever
                        // the depth.
                        let left = self.checks_left.get();
                        if left == 0
                            || !matches!(items.next(), Some(InlineItem::LineBreak(c)) if *c == ccs.clear)
                        {
                            return None;
                        }
                        self.checks_left.set(left - 1);
                        continue;
                    }
                    if open.is_empty() && matches!(ccs.display, Display::Block | Display::FlowRoot)
                    {
                        // A block child of `el`: the end of the run.
                        return items.next().is_none().then_some((
                            Some((ch, ccs)),
                            cur.4,
                            computed,
                        ));
                    }
                    if e.namespace == lode_dom::Namespace::Html
                        && e.name == "img"
                        && matches!(ccs.display, Display::Inline | Display::InlineBlock)
                    {
                        // An image is a leaf (no children, no `::before` or `::after`) whose box
                        // reads the image map and the `alt` attribute: it is generated again, as
                        // `collect_element` generates it, in place of the kept one. No counter
                        // change, so generating it touches no other state.
                        let left = self.checks_left.get();
                        if left == 0
                            || !ccs.counter_reset.is_empty()
                            || !ccs.counter_increment.is_empty()
                            || !ccs.counter_set.is_empty()
                        {
                            return None;
                        }
                        self.checks_left.set(left - 1);
                        match items.next() {
                            Some(InlineItem::Atomic(a)) if a.node.node == Some(ch) => {
                                match self.atomic(ch, ccs, cur.1.wraps(), cur.2, cur.3 + 1) {
                                    // Only replaced leaves are eligible here. An alt
                                    // label owns a float and an anonymous text block,
                                    // so rebuild the containing run on failure.
                                    InlineItem::Atomic(fresh)
                                        if fresh.node.replaced().is_some() =>
                                    {
                                        *a = fresh;
                                    }
                                    _ => return None,
                                }
                            }
                            _ => return None,
                        }
                        continue;
                    }
                    if ccs.display == Display::InlineBlock {
                        // `collect_element` pushes the atomic item of `atomic` (the opacity of
                        // the inline elements around it written to its style, which must leave
                        // the allocation as it is), whose box is checked as a kept block below
                        // the walk. Its intrinsic sizes are those of the last layout: dropped.
                        let alpha = ccs.opacity.clamp(0.0, 1.0) * cur.2;
                        match items.next() {
                            Some(InlineItem::Atomic(a))
                                if a.node.node == Some(ch)
                                    && a.wrap == cur.1.wraps()
                                    && alpha.to_bits() == ccs.opacity.to_bits() =>
                            {
                                a.intrinsic.set(None);
                                atomics.push((ch, ccs, cur.3 + 1, &mut a.node));
                            }
                            _ => return None,
                        }
                        continue;
                    }
                    let left = self.checks_left.get();
                    if left == 0 || cur.3 + 1 >= MAX_DEPTH || !self.plain_inline(ch, e, ccs) {
                        return None;
                    }
                    self.checks_left.set(left - 1);
                    let alpha = cur.2 * ccs.opacity.clamp(0.0, 1.0);
                    // As `collect_element` decides it for an inline element (the same terms, the
                    // DOM lookup last).
                    let boxed = element_has_box(self.doc, ch, ccs, cur.1);
                    if boxed {
                        match items.next() {
                            Some(InlineItem::Open(o))
                                if o.node == ch
                                    && SharedStyle::ptr_eq(&o.style, ccs)
                                    && o.alpha.to_bits() == alpha.to_bits()
                                    && o.first_line.is_none()
                                    && o.abs.is_none() => {}
                            _ => return None,
                        }
                    }
                    let mut frame = false;
                    if !same_generated!(ch, PseudoElement::Before, alpha, frame) {
                        return None;
                    }
                    let inner = (
                        ch,
                        ccs,
                        alpha,
                        cur.3 + 1,
                        self.doc.flat_children(ch),
                        boxed,
                        frame,
                    );
                    open.push(std::mem::replace(&mut cur, inner));
                }
                _ => {}
            }
        }
        items.next().is_none().then_some((None, cur.4, computed))
    }

    /// Whether the element `ch` (`e`, with style `cs`) of a kept block's inline content generates
    /// only what [`Builder::same_inline_content`] checks: an HTML `inline` element whose
    /// generation is an optional inline box around the items of its children (not `<br>`, which
    /// the walk checks before with [`plain_br`] and which is listed here as a guard, a replaced
    /// element, form control or `details`), that changes no counter (no counter
    /// properties and not `li`, `ol`, `ul` or `menu`, whose `list-item` changes are implicit),
    /// has no `::before` or `::after` style and is in no first-line context (its `Open` item and
    /// its text items would get a first-line style). Its own `::first-letter` and `::first-line`
    /// rules do not apply (they apply to block containers only).
    fn plain_inline(&self, ch: NodeId, e: &lode_dom::ElementData, cs: &SharedStyle) -> bool {
        e.namespace == lode_dom::Namespace::Html
            && cs.display == Display::Inline
            && !matches!(
                e.name.as_str(),
                "br" | "wbr"
                    | "img"
                    | "video"
                    | "canvas"
                    | "input"
                    | "textarea"
                    | "select"
                    | "button"
                    | "progress"
                    | "meter"
                    | "iframe"
                    | "details"
                    | "li"
                    | "ol"
                    | "ul"
                    | "menu"
            )
            && cs.counter_reset.is_empty()
            && cs.counter_increment.is_empty()
            && cs.counter_set.is_empty()
            && !cs.has_style_containment()
            && self.styles.first_line(ch).is_none()
    }

    /// What [`Builder::generated`] pushes for the `which` pseudo-element of `el` (with style
    /// `ps`), whose inline content has opacity `alpha`, as far as a kept block's check goes:
    /// `Some(None)` when it generates nothing, `Some(Some((text, opacity)))` for an inline text
    /// run (possibly between Open and Close) with no first-line style (and counter properties of its own only
    /// where [`Builder::counter_ops`] applies them), which
    /// is one text item of the element with the style derived from `ps` with that opacity (see
    /// [`same_generated_item`]), `None` for anything else. The text is computed now, as
    /// [`Builder::generated`] computes it, from the counter and quote state at this point and
    /// the element's attributes: `content` may hold strings, `attr()`, `counter()` and
    /// `counters()` of counters in scope (whose reading instantiates nothing, so it does not
    /// depend on any omitted counter frames; and the kept subtree
    /// changes no counter but through the counter properties of pseudo-elements in the root's
    /// own content, so the values are those at its place), and quotes in the walk of the
    /// kept root's own inline content ([`Builder::in_root_content`]), which is in tree order: a quote
    /// changes the quote depth for what follows. Computed text needs room for a whole string in
    /// the document's budget, so that what it takes does not depend on the order of the walk.
    /// The quote depth and the budget before the first computed text of a check are saved in
    /// [`Builder::render_state`], for [`Builder::reused`] to put back when the check fails.
    #[inline(never)]
    fn generated_text(
        &self,
        el: NodeId,
        which: PseudoElement,
        ps: &SharedStyle,
        alpha: f32,
        frame: &mut bool,
    ) -> Option<Option<(String, f32)>> {
        let Some(content) = ps.content.as_ref() else {
            return Some(None);
        };
        if ps.display == Display::None
            || self
                .doc
                .element(el)
                .is_some_and(|e| matches!(e.name.as_str(), "br" | "wbr"))
        {
            return Some(None);
        }
        if ps.display != Display::Inline || self.styles.first_line_pseudo(el, which).is_some() {
            return None;
        }
        let ops = !ps.counter_reset.is_empty()
            || !ps.counter_increment.is_empty()
            || !ps.counter_set.is_empty();
        if ops && !self.counter_ops(el, ps, frame) {
            return None;
        }
        let mut state = self.counters.borrow_mut();
        let mut strings = true;
        for i in content.iter() {
            use lode_css::ContentItem as C;
            let ok = match i {
                C::Text(_) => continue,
                C::Attr(_) => true,
                C::Counter { name, .. } | C::Counters { name, .. } => state.in_scope(name),
                C::OpenQuote | C::CloseQuote | C::NoOpenQuote | C::NoCloseQuote => {
                    if let Some(kept) = self.kept
                        && let Ok(mut kept) = kept.try_borrow_mut()
                    {
                        kept.quotes = true;
                    }
                    self.in_root_content(el)
                }
                C::Image(_) | C::ImageSet(_) => false,
            };
            if !ok {
                return None;
            }
            strings = false;
        }
        // Once counter properties changed counters in this check, only the walk of the root's
        // own content (in tree order) may read them: the rest of the check comes after it.
        if !strings && !ops && self.saved_counters.borrow().is_some() && !self.in_root_content(el) {
            return None;
        }
        if !strings {
            if state.dynamic_room() < lode_css::MAX_CONTENT_BYTES {
                return None;
            }
            if self.render_state.get().is_none() {
                self.render_state.set(Some(state.render_state()));
            }
        }
        let element = self.doc.element(el);
        let text = state.render(content, &ps.quotes, |n| element.and_then(|e| e.attr(n)));
        if text.is_empty() {
            return Some(None);
        }
        Some(Some((text, alpha * ps.opacity.clamp(0.0, 1.0))))
    }

    /// Applies the counter properties of the `::before` or `::after` (style `ps`) of `el` in the
    /// check of a kept box, as [`Builder::generated`] applies them at that point, when that can
    /// be done exactly: in the walk of the kept root's own inline content
    /// ([`Builder::in_root_content`], in tree order, which is the order they change the
    /// counters in). A reset opens a frame lazily. An inline element closes it after its
    /// `::after`, the root after the last run. This requires every counter
    /// that `counter-increment` and `counter-set` name in scope after the reset (else applying
    /// them instantiates one in the current frame). The counter state before the first such
    /// change in a check is saved ([`Builder::saved_counters`]) and put back if the check fails.
    /// `false` (nothing applied) when the properties cannot be applied so.
    #[cold]
    #[inline(never)]
    fn counter_ops(&self, el: NodeId, ps: &SharedStyle, frame: &mut bool) -> bool {
        if let Some(kept) = self.kept
            && let Ok(mut kept) = kept.try_borrow_mut()
        {
            kept.quotes = true;
        }
        let root = self.kept_root.get() == Some(el);
        if !self.in_root_content(el) {
            return false;
        }
        let reset = |n: &str| ps.counter_reset.iter().any(|o| &*o.name == n);
        {
            let state = self.counters.borrow();
            if !ps
                .counter_increment
                .iter()
                .chain(ps.counter_set.iter())
                .all(|o| reset(&o.name) || state.in_scope(&o.name))
            {
                return false;
            }
            if self.saved_counters.borrow().is_none() {
                *self.saved_counters.borrow_mut() = Some(state.clone());
            }
        }
        let mut state = self.counters.borrow_mut();
        if !ps.counter_reset.is_empty()
            && !(if root {
                self.root_frame.replace(true)
            } else {
                std::mem::replace(frame, true)
            })
        {
            state.enter_frame();
        }
        // `ListInfo` of an inline pseudo-element: no implicit `list-item` change.
        state.apply(
            &ps.counter_reset,
            &ps.counter_increment,
            &ps.counter_set,
            &crate::counters::ListInfo::default(),
        );
        true
    }

    /// Whether the `which` pseudo-element of the container `el` generates nothing now (see
    /// [`Builder::generated_text`]), at the end of a run of its children that has no anonymous
    /// block: its first run, for `::before`, or its last, for `::after`.
    fn generates_nothing(&self, el: NodeId, which: PseudoElement) -> bool {
        self.styles.pseudo_shared(el, which).is_none_or(|ps| {
            if has_inline_box(ps) {
                return false;
            }
            match self.generated_text(el, which, ps, 1.0, &mut false) {
                Some(None) => true,
                Some(Some((text, _))) => {
                    ps.white_space_collapse == WhiteSpaceCollapse::Collapse
                        && ps.wraps()
                        && text.chars().all(is_collapsible_ws)
                }
                None => false,
            }
        })
    }

    /// Whether the element `el`, whose generated text the check of a kept box computes, is the
    /// kept root ([`Builder::kept_root`]) or an inline element of its inline content: the walk
    /// of that content is the first of the check and in tree order (the boxes of inline-blocks
    /// and of a container's blocks are checked after it, and a container's runs before its
    /// blocks). The elements up to the root are `display: inline` (the walk descends only into
    /// those; an `inline-block` or a block is the root of a walk of its own).
    #[cold]
    fn in_root_content(&self, el: NodeId) -> bool {
        let Some(root) = self.kept_root.get() else {
            return false;
        };
        std::iter::once(el)
            .chain(self.doc.flat_ancestors(el))
            .take(MAX_DEPTH)
            .find(|&a| {
                a == root
                    || self
                        .styles
                        .shared(a)
                        .is_none_or(|s| s.display != Display::Inline)
            })
            == Some(root)
    }

    /// Whether `el` (with style `cs`) generates a plain block's box: an HTML `block` or
    /// `flow-root` element (below the root of a kept subtree also `inline-block`, the box of an
    /// atomic inline) that is not a replaced element, form control or `details`
    /// (`check_mark`, `img`, `control_children`, `select_arrow`: any other
    /// element is none of these, whatever its attributes), with no `::first-letter` or
    /// `::first-line` style (its `::before` and `::after` are checked by the walk of its inline
    /// content, or of a container's first and last runs). Below the root of a kept subtree,
    /// also in flow and no counter change: no counter properties and not `li`, `ol`, `ul` or
    /// `menu`.
    fn plain_block(&self, el: NodeId, cs: &SharedStyle, root: bool) -> bool {
        let Some(e) = self.doc.element(el) else {
            return false;
        };
        let plain = e.namespace == lode_dom::Namespace::Html
            && (matches!(cs.display, Display::Block | Display::FlowRoot)
                || (root && cs.display.is_list_item())
                || (!root && cs.display == Display::InlineBlock))
            && (root || !is_out_of_flow(cs))
            && !matches!(
                e.name.as_str(),
                "img"
                    | "wbr"
                    | "canvas"
                    | "video"
                    | "input"
                    | "textarea"
                    | "select"
                    | "button"
                    | "progress"
                    | "meter"
                    | "iframe"
                    | "details"
                    | "fieldset"
            )
            && (root
                || (cs.counter_reset.is_empty()
                    && cs.counter_increment.is_empty()
                    && cs.counter_set.is_empty()
                    && !matches!(e.name.as_str(), "li" | "ol" | "ul" | "menu")))
            && cs.content_image().is_none()
            && !cs.has_style_containment()
            && !self.styles.has_first_letter(el)
            && !self.styles.has_first_line(el)
            && self.styles.first_line(el).is_none();
        debug_assert!(
            !plain
                || (self.check_mark(el).is_none()
                    && self.select_arrow(el).is_none()
                    && lode_dom::forms::control_text(self.doc, el).is_none())
        );
        plain
    }

    #[inline(never)]
    fn push_table_part(
        &self,
        c: NodeId,
        cs: &SharedStyle,
        in_inline: bool,
        depth: usize,
        out: &mut Vec<Child>,
    ) {
        out.push(Child::Table(self.block(c, cs, depth), in_inline));
    }

    #[inline(never)]
    fn push_atomic(
        &self,
        c: NodeId,
        cs: &SharedStyle,
        wrap: bool,
        alpha: f32,
        depth: usize,
        out: &mut Vec<Child>,
    ) {
        out.push(Child::Inline(self.atomic(c, cs, wrap, alpha, depth)));
    }

    #[inline(never)]
    fn push_open(&self, c: NodeId, cs: &SharedStyle, alpha: f32, out: &mut Vec<Child>) {
        let first_line = crate::zoom::first_line(self.styles, c);
        out.push(Child::Inline(open_item(c, cs, alpha, first_line.as_ref())));
    }

    /// The image of the `content` item `item`, or an empty box while it is not there.
    fn content_image(&self, item: &lode_css::ContentItem, style: &SharedStyle) -> Box<BoxExtra> {
        let (url, density) = match item {
            lode_css::ContentItem::Image(url) => (Some(url), 1.0),
            lode_css::ContentItem::ImageSet(set) => {
                let chosen = set.chosen();
                (chosen.map(|o| &o.url), chosen.map_or(1.0, |o| o.resolution))
            }
            _ => (None, 1.0),
        };
        let image = url.and_then(|u| self.images.urls.get(u));
        Box::new(BoxExtra::Replaced(ReplacedContent {
            image: image
                .map(|i| crate::ImageEntry::from(i.clone()))
                .and_then(|e| e.image_for(style.image_orientation)),
            canvas_size: None,
            control: None,
            density: crate::replaced::sane_density(density),
            svg: None,
        }))
    }

    /// The image `item` in the `content` of a pseudo-element with style `ps`: an anonymous inline
    /// image, which the size of the pseudo-element's own box does not change.
    #[inline(never)]
    fn content_image_item(
        &self,
        item: &lode_css::ContentItem,
        ps: &SharedStyle,
        order: crate::BoxOrder,
        opacity: f32,
    ) -> InlineItem {
        let mut style = boxed_inherit(ps);
        style.display = Display::InlineBlock;
        // Where the engine finds what to load (see [`crate::content_urls`]).
        style.content = Some(Arc::from([item.clone()]));
        set_opacity(&mut style, opacity);
        InlineItem::Atomic(Box::new(AtomicItem {
            node: BoxNode {
                kind: BoxKind::InlineBlock,
                extra: Some(self.content_image(item, ps)),
                style,
                content: BoxContent::Blocks(Vec::new()),
                first_line: None,
                node: None,
                order,
                abs: Vec::new(),
                inline_relative: None,
            },
            wrap: ps.wraps(),
            intrinsic: Cell::new(None),
        }))
    }

    /// Appends the box generated by `el`'s `::before` / `::after`, if it has one.
    #[inline(never)]
    fn generated(
        &self,
        el: NodeId,
        which: PseudoElement,
        parent_style: &ComputedStyle,
        alpha: f32,
        out: &mut Vec<Child>,
    ) {
        let Some(ps) = crate::zoom::pseudo(self.styles, el, which) else {
            return;
        };
        let ps: &SharedStyle = &ps;
        let Some(items) = ps.content.as_ref() else {
            return;
        };
        // `<br>` has no content to put the box in.
        let element = self.doc.element(el);
        if ps.display == Display::None
            || element.is_some_and(|e| matches!(e.name.as_str(), "br" | "wbr"))
        {
            return;
        }
        if let Some(kept) = self.kept
            && order_dependent(ps)
            && let Ok(mut kept) = kept.try_borrow_mut()
        {
            kept.quotes = true;
        }
        // The pseudo-element is a box in tree order: its counter properties apply, then its
        // content is evaluated against the counters and quote depth at this point.
        // Each part is an image or the text of the items between two of them.
        let parts: Vec<Result<Arc<str>, &lode_css::ContentItem>> = {
            let mut state = self.counters.borrow_mut();
            let info = crate::counters::ListInfo {
                item: ps.display.is_list_item(),
                ..Default::default()
            };
            state.apply(
                &ps.counter_reset,
                &ps.counter_increment,
                &ps.counter_set,
                &info,
            );
            let image = |i: &lode_css::ContentItem| {
                use lode_css::ContentItem as C;
                matches!(i, C::Image(_) | C::ImageSet(_))
            };
            items
                .chunk_by(|a, b| !image(a) && !image(b))
                .filter_map(|run| match run {
                    [item] if image(item) => Some(Err(item)),
                    _ => {
                        let attr = |n: &str| element.and_then(|e| e.attr(n));
                        let text = state.render(run, &ps.quotes, attr);
                        (!text.is_empty()).then(|| Ok(Arc::from(text)))
                    }
                })
                .collect()
        };
        let run = |opacity: f32| -> Vec<Child> {
            let order = self.pseudo_order(el, which);
            parts
                .iter()
                .map(|part| {
                    Child::Inline(match part {
                        Ok(text) => InlineItem::Text {
                            node: el,
                            style: shared_text_style(ps, opacity),
                            generated: Some(text.clone()),
                            first_line: crate::zoom::first_line_pseudo(self.styles, el, which)
                                .map(|f| boxed_text_style(&f, opacity)),
                            option_selected: false,
                        },
                        Err(item) => self.content_image_item(item, ps, order, opacity),
                    })
                })
                .collect()
        };
        match ps.display {
            Display::None => {}
            // The generated content is a text run in the parent (CSS Display 3 §2.5).
            Display::Contents => out.extend(run(alpha)),
            Display::Block
            | Display::FlowRoot
            | Display::GridLanes
            | Display::ListItem
            | Display::FlowRootListItem
            | Display::RunIn
            | Display::Table
            | Display::TableRowGroup
            | Display::TableHeaderGroup
            | Display::TableFooterGroup
            | Display::TableRow
            | Display::TableCell
            | Display::TableCaption => {
                // Generated text has no out-of-flow children, so `abs` is always empty. A
                // generated table, row group or row is a block (it holds only text); a generated
                // cell or caption is a table-internal box.
                let (content, abs) = group(run(1.0), ps, self.doc);
                let mut style = boxed_clone(ps);
                let internal = matches!(ps.display, Display::TableCell | Display::TableCaption);
                if !internal
                    && !matches!(
                        ps.display,
                        Display::ListItem
                            | Display::FlowRootListItem
                            | Display::FlowRoot
                            | Display::RunIn
                    )
                {
                    // An empty table as in a clearfix keeps margins apart too.
                    style.display = if ps.display == Display::Table {
                        Display::FlowRoot
                    } else {
                        Display::Block
                    };
                }
                let b = BoxNode {
                    first_line: None,
                    kind: BoxKind::Block,
                    node: None,
                    order: self.pseudo_order(el, which),
                    style,
                    content,
                    abs,
                    extra: None,
                    inline_relative: None,
                };
                out.push(if internal {
                    Child::Table(b, false)
                } else if is_out_of_flow(ps) {
                    Child::Abs(b)
                } else {
                    Child::Block(b)
                });
            }
            Display::TableColumn | Display::TableColumnGroup => {}
            Display::InlineBlock
            | Display::InlineGridLanes
            | Display::InlineTable
            | Display::Ruby
            | Display::RubyBase
            | Display::RubyText
            | Display::RubyBaseContainer
            | Display::RubyTextContainer => {
                let (content, abs) = group(run(1.0), ps, self.doc);
                let mut node = BoxNode {
                    first_line: None,
                    kind: BoxKind::InlineBlock,
                    node: None,
                    order: self.pseudo_order(el, which),
                    style: boxed_clone(ps),
                    content,
                    abs,
                    extra: None,
                    inline_relative: None,
                };
                // A generated `inline-table` holds only text: it is an `inline-block`.
                node.style.display = Display::InlineBlock;
                // The opacity of the inline elements around the box applies to it as a whole.
                set_opacity(&mut node.style, ps.opacity.clamp(0.0, 1.0) * alpha);
                out.push(Child::Inline(InlineItem::Atomic(Box::new(AtomicItem {
                    node,
                    wrap: parent_style.wraps(),
                    intrinsic: Cell::new(None),
                }))));
            }
            Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid => {
                // The generated text is the container's one (anonymous) flex or grid item.
                let mut items = Vec::new();
                let mut pending = run(1.0)
                    .into_iter()
                    .filter_map(|c| match c {
                        Child::Inline(i) => Some(i),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                flush_anonymous(&mut pending, &mut items, ps, self.doc);
                let mut node = BoxNode {
                    first_line: None,
                    kind: BoxKind::Block,
                    node: None,
                    order: self.pseudo_order(el, which),
                    style: boxed_clone(ps),
                    content: BoxContent::Blocks(items),
                    abs: Vec::new(),
                    extra: None,
                    inline_relative: None,
                };
                if matches!(ps.display, Display::Flex | Display::Grid) {
                    out.push(if is_out_of_flow(ps) {
                        Child::Abs(node)
                    } else {
                        Child::Block(node)
                    });
                } else {
                    node.kind = BoxKind::InlineBlock;
                    set_opacity(&mut node.style, ps.opacity.clamp(0.0, 1.0) * alpha);
                    out.push(Child::Inline(InlineItem::Atomic(Box::new(AtomicItem {
                        node,
                        wrap: parent_style.wraps(),
                        intrinsic: Cell::new(None),
                    }))));
                }
            }
            Display::Inline => {
                let a = alpha * ps.opacity.clamp(0.0, 1.0);
                let boxed = has_inline_box(ps);
                if boxed {
                    let fl = crate::zoom::first_line_pseudo(self.styles, el, which);
                    out.push(Child::Inline(open_item(el, ps, a, fl.as_ref())));
                }
                out.extend(run(a));
                if boxed {
                    out.push(Child::Inline(InlineItem::Close));
                }
            }
        }
    }
}

/// The empty principal box of a column or a content-hidden element.
fn column_leaf(el: NodeId, order: crate::BoxOrder, style: &SharedStyle) -> BoxNode {
    BoxNode {
        first_line: None,
        kind: BoxKind::Block,
        node: Some(el),
        order,
        style: boxed_clone(style),
        content: BoxContent::Blocks(Vec::new()),
        extra: None,
        abs: Vec::new(),
        inline_relative: None,
    }
}

/// Whether a `::details-content` display generates an atomic inline-level box in a block
/// context.
fn is_inline_pseudo_display(display: Display) -> bool {
    matches!(
        display,
        Display::InlineBlock
            | Display::InlineFlex
            | Display::InlineGrid
            | Display::InlineGridLanes
            | Display::InlineTable
            | Display::Ruby
            | Display::RubyBase
            | Display::RubyText
            | Display::RubyBaseContainer
            | Display::RubyTextContainer
    )
}

/// The blockified style of a pseudo-element that is a flex or grid item (CSS Display 3 §2.7).
fn blockified_pseudo(ps: &SharedStyle) -> SharedStyle {
    let display = match ps.display {
        Display::Inline | Display::InlineBlock | Display::Ruby => Display::Block,
        Display::InlineFlex => Display::Flex,
        Display::InlineGrid => Display::Grid,
        Display::InlineGridLanes => Display::GridLanes,
        Display::InlineTable => Display::Table,
        d if d.is_ruby_internal() => Display::Block,
        Display::TableRowGroup
        | Display::TableHeaderGroup
        | Display::TableFooterGroup
        | Display::TableRow
        | Display::TableColumnGroup
        | Display::TableColumn
        | Display::TableCell
        | Display::TableCaption => Display::Block,
        d => d,
    };
    if display == ps.display {
        ps.clone()
    } else {
        SharedStyle::derived(ps, derive::DISPLAY | display as u64, |s| {
            let mut s = s.clone();
            s.display = display;
            s
        })
    }
}

/// Whether `display` is `table-column` or `table-column-group`.
fn is_column(display: Display) -> bool {
    matches!(display, Display::TableColumn | Display::TableColumnGroup)
}

/// Whether `e` is an HTML `<br>`. One that generates anything is a line break, whatever its style
/// says (its `display`, `float`, `position`, `content` and margins change nothing), as in browsers;
/// only `clear` counts.
pub(crate) fn is_br(e: &lode_dom::ElementData) -> bool {
    e.name == "br" && e.namespace == lode_dom::Namespace::Html
}

/// Whether the element `e` (with style `cs`, which generates boxes) of a kept block's inline
/// content generates exactly one [`InlineItem::LineBreak`] and changes nothing else: an HTML
/// `<br>` with no counter properties. `collect_element` gives such an
/// element a line break and nothing else: no `::before` or `::after` (`generated` skips
/// `<br>`), none of its children, no style but `clear`, and no implicit counter change
/// (`list_info` changes nothing for `br`).
fn plain_br(e: &lode_dom::ElementData, cs: &ComputedStyle) -> bool {
    is_br(e)
        && cs.counter_reset.is_empty()
        && cs.counter_increment.is_empty()
        && cs.counter_set.is_empty()
}

/// Ends an inline element. Out of line, as the functions that push a [`Child`] for
/// [`Builder::collect_element`] are: a debug build gives each of them room in the frame, which
/// there is one of for every level of the document.
#[inline(never)]
fn push_close(out: &mut Vec<Child>) {
    out.push(Child::Inline(InlineItem::Close));
}

/// See [`push_close`].
#[inline(never)]
fn push_line_break(out: &mut Vec<Child>, style: &ComputedStyle) {
    out.push(Child::Inline(InlineItem::LineBreak(style.clear)));
}

/// Whether an inline element needs its own box in the item list: it paints a background or
/// border, takes horizontal space with padding or margin (vertical padding and margin alone
/// have no effect on an inline box), has a `vertical-align` other than `baseline` (the
/// content in it is shifted relative to the element's baseline), sets `alignment-baseline`
/// or `dominant-baseline` (including inheriting `dominant-baseline: auto` in a vertical
/// writing mode, where it is `central`), is positioned relatively with an
/// offset (`position: relative` and a `top`, `right`, `bottom` or `left` other than `auto`: its
/// content is moved by the offset on each line), or sets up a bidi embedding, isolate or override
/// (`unicode-bidi` other than `normal`).
pub(crate) fn has_inline_box(s: &ComputedStyle) -> bool {
    let zero_lp = |v: &LengthPercentage| matches!(*v, LengthPercentage::Px(p) if p == 0.0);
    // By reference: a copy of a `calc()` margin would count its reference up and down.
    let zero_m = |v: &LengthPercentageAuto| {
        matches!(v, LengthPercentageAuto::Auto)
            || matches!(*v, LengthPercentageAuto::Px(p) if p == 0.0)
    };
    let b = s.border_width;
    !s.white_space_trim.is_none()
        || s.vertical_align != VerticalAlign::Baseline
        // `alignment-baseline` and `dominant-baseline` align the element's box with its
        // parent's baselines and its contents with its own (CSS Inline Layout 3 §4.1,
        // §4.2.2).
        || s.alignment_baseline != lode_css::AlignmentBaseline::Baseline
        || s.dominant_baseline != lode_css::DominantBaseline::Auto
        // `dominant-baseline: auto` is `central` in vertical writing modes with `mixed` or
        // `upright` text-orientation (CSS Inline Layout 3 §4.1), so the element's box
        // aligns to its parent's central baseline.
        || (s.writing_mode.is_vertical()
            && s.dominant_baseline == lode_css::DominantBaseline::Auto
            && s.text_orientation != lode_css::TextOrientation::Sideways)
        // A relatively positioned element is the containing block of the out-of-flow boxes
        // in it (CSS 2.1 §10.1), whose fragments are found through its `Open` item.
        || s.position == Position::Relative
        // An embedding, isolate or override is a bidi boundary inside the paragraph.
        || s.unicode_bidi != lode_css::UnicodeBidi::Normal
        || !s.background_color.is_transparent()
        || !s.background_image.is_empty()
        // A `border-image` is drawn on every fragment (replacing the border styles).
        || crate::inline::has_border_image(s)
        // An outline is drawn around each line fragment of the element.
        || s.outline_style != lode_css::BorderStyle::None
        || b.top > 0.0
        || b.right > 0.0
        || b.bottom > 0.0
        || b.left > 0.0
        || !zero_lp(&s.padding.left)
        || !zero_lp(&s.padding.right)
        || !zero_lp(&s.padding.top)
        || !zero_lp(&s.padding.bottom)
        || !zero_m(&s.margin.left)
        || !zero_m(&s.margin.right)
}

/// Whether the inline element `el` with style `cs`, in an element with style `parent`, gets an
/// inline box: also without looks of its own ([`has_inline_box`]) when it is empty, or when its
/// line height or font is not its parent's and other elements are in it, as it counts for the
/// height of its lines where none of its own text is (CSS 2.1 §10.8.1).
fn element_has_box(doc: &Document, el: NodeId, cs: &ComputedStyle, parent: &ComputedStyle) -> bool {
    has_inline_box(cs)
        || no_text_or_element(doc, el)
        || ((cs.font_size != parent.font_size
            || cs.line_height != parent.line_height
            || cs.font_family != parent.font_family
            || cs.font_family_names != parent.font_family_names)
            && (doc.flat_children(el)).any(|c| matches!(doc.data(c), NodeData::Element(_))))
}

/// Whether nothing but white space and comments is in `el`, so that no text or box tells where
/// it is. An element with more than four such children counts as having content.
fn no_text_or_element(doc: &Document, el: NodeId) -> bool {
    let mut children = doc.flat_children(el);
    children.by_ref().take(4).all(|c| match doc.data(c) {
        NodeData::Text(t) => t.chars().all(is_collapsible_ws),
        NodeData::Element(_) => false,
        _ => true,
    }) && children.next().is_none()
}

/// The `Open` item of an inline element; out of line so the style copy stays off the
/// recursive frames.
#[inline(never)]
pub(crate) fn open_item(
    node: NodeId,
    style: &SharedStyle,
    alpha: f32,
    first_line: Option<&ComputedStyle>,
) -> InlineItem {
    InlineItem::Open(Box::new(OpenItem {
        node,
        style: boxed_clone(style),
        alpha,
        first_line: first_line.map(boxed_copy),
        abs: None,
    }))
}

/// `a == b`, or `b` holds a NaN (then it is not equal to itself and there is nothing to compare).
#[allow(clippy::eq_op)]
fn equal_or_nan(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    a == b || b != b
}

/// Sets the `opacity` of a box style. Writing through a shared style copies it, so the style
/// stays shared when the value is already the one wanted (the usual opacity 1 in an opaque run).
fn set_opacity(style: &mut SharedStyle, opacity: f32) {
    if style.opacity.to_bits() != opacity.to_bits() {
        style.opacity = opacity;
    }
}

/// `style`, that of a flex or grid container, for a block or inline-block.
#[inline(never)]
fn field_block(style: &SharedStyle) -> SharedStyle {
    let display = match style.display {
        Display::Flex | Display::Grid | Display::GridLanes => Display::Block,
        _ => Display::InlineBlock,
    };
    SharedStyle::derived(style, derive::DISPLAY | display as u64, |s| {
        let mut s = s.clone();
        s.display = display;
        s
    })
}

/// Heap copies of styles, out of line so the large `ComputedStyle` temporary lives in
/// this frame and not in the recursive ones.
#[inline(never)]
fn boxed_clone(style: &SharedStyle) -> SharedStyle {
    style.clone()
}

/// A shared copy of a style that is not shared yet.
#[inline(never)]
fn boxed_copy(style: &ComputedStyle) -> SharedStyle {
    SharedStyle::new(style.clone())
}

/// The keys of the styles derived in this crate (see [`SharedStyle::derived`]). The low 32 bits
/// are the argument, when there is one.
pub(crate) mod derive {
    pub(crate) const TEXT: u64 = 1 << 32;
    pub(crate) const ANONYMOUS: u64 = 2 << 32;
    pub(crate) const INHERIT: u64 = 3 << 32;
    /// The argument is the display's number.
    pub(crate) const DISPLAY: u64 = 4 << 32;
    pub(crate) const ZOOM: u64 = 5 << 32;
    /// The argument is the display's number.
    pub(crate) const TABLE_PART: u64 = 6 << 32;
    /// The box of the label in a drop-down.
    pub(crate) const MENU_LABEL: u64 = 7 << 32;
    /// The button of a file input.
    pub(crate) const FILE_BUTTON: u64 = 8 << 32;
    /// A legend over a border; the argument is how far up it moves, as the bits of an `f32`.
    pub(crate) const LEGEND: u64 = 9 << 32;
    /// The box of a `fieldset` with a legend, and that of its other content.
    pub(crate) const FIELDSET: u64 = 10 << 32;
    pub(crate) const FIELDSET_CONTENT: u64 = 11 << 32;
    /// An inline element after a block inside it.
    pub(crate) const CONTINUED: u64 = 12 << 32;
    /// The text of a `<wbr>`.
    pub(crate) const WORD_BREAK: u64 = 13 << 32;
    /// An option row of a list box.
    pub(crate) const LIST_ROW: u64 = 14 << 32;
    /// An `optgroup` box of a list box.
    pub(crate) const LIST_GROUP: u64 = 15 << 32;
    /// The box of one field in a date or time input.
    pub(crate) const DATE_FIELD: u64 = 16 << 32;
    /// The label row of a list box `optgroup`.
    pub(crate) const LIST_LABEL: u64 = 17 << 32;
}

/// The space on each side of a field in a date or time input, in px.
pub(crate) const DATE_FIELD_PADDING: f32 = 1.0;

/// The room for the arrow of a drop-down after its label, and that before and around the label,
/// in px: those of Chromium.
pub(crate) const MENU_PADDING: lode_css::Edges<f32> = lode_css::Edges {
    top: 1.0,
    right: 16.0,
    bottom: 1.0,
    left: 4.0,
};

/// The style of the box of one field in the date or time input with the style `s`.
fn date_field_style(s: &ComputedStyle) -> ComputedStyle {
    let mut b = ComputedStyle::inherit_from(s);
    let side = lode_css::LengthPercentage::Px(DATE_FIELD_PADDING * s.effective_zoom);
    b.padding.left = side.clone();
    b.padding.right = side;
    b
}

/// The `appearance` of the label of a drop-down: a normal line of it is as high as its font,
/// without the line gap (see `vertical_metrics`), as in Chromium.
pub(crate) const MENU_LINE: lode_css::Appearance =
    lode_css::Appearance::Compat(lode_css::CompatAppearance::Menulist);

/// The style of the box around the label of the drop-down `s`. Its lines have the height of the
/// font, whatever the `line-height` is; without a native appearance the `line-height` counts.
fn menu_label_style(s: &ComputedStyle) -> ComputedStyle {
    let mut label = anonymous_style(s);
    label.appearance = MENU_LINE;
    if !s.appearance.draws_native() {
        return label;
    }
    let px = |v: f32| lode_css::LengthPercentage::Px(v * s.effective_zoom);
    let p = MENU_PADDING;
    let (left, right) = if s.direction == lode_css::Direction::Rtl {
        (p.right, p.left)
    } else {
        (p.left, p.right)
    };
    label.padding = lode_css::Edges {
        top: px(p.top),
        right: px(right),
        bottom: px(p.bottom),
        left: px(left),
    };
    label.line_height = lode_css::LineHeight::Normal;
    label
}

/// The style of the principal box of a `fieldset`: a formatting context of its own.
fn fieldset_frame(style: &SharedStyle) -> SharedStyle {
    SharedStyle::derived(style, derive::FIELDSET, |s| {
        let mut s = s.clone();
        s.display = match s.display {
            Display::InlineBlock | Display::InlineFlex | Display::InlineGrid => {
                Display::InlineBlock
            }
            _ => Display::FlowRoot,
        };
        s
    })
}

/// The style of the button of the file input `s`: that of a `<button>`, with a gap after it.
fn file_button_style(s: &ComputedStyle, disabled: bool) -> ComputedStyle {
    let mut b = anonymous_style(s);
    let px = |v: f32| lode_css::LengthPercentage::Px(v * s.effective_zoom);
    let gray = |v: u8, a: u8| lode_css::Color {
        r: v,
        g: v,
        b: v,
        a,
    };
    b.display = Display::InlineBlock;
    b.appearance = s.appearance;
    b.padding = lode_css::Edges {
        top: px(1.0),
        right: px(6.0),
        bottom: px(1.0),
        left: px(6.0),
    };
    b.border_width = lode_css::Edges::all(2.0 * s.effective_zoom);
    b.border_style = lode_css::Edges::all(lode_css::BorderStyle::Outset);
    // Those of the user agent style sheet.
    let dark = s.color_scheme.uses_dark();
    let (edge, face, text) = match (disabled, dark) {
        (false, false) => (gray(0, 255), gray(239, 255), gray(0, 255)),
        (false, true) => (gray(255, 255), gray(107, 255), gray(255, 255)),
        (true, false) => (gray(118, 77), gray(239, 77), gray(16, 77)),
        (true, true) => (
            gray(195, 77),
            lode_css::Color {
                r: 19,
                ..gray(1, 77)
            },
            gray(255, 77),
        ),
    };
    b.border_color = lode_css::Edges::all(edge);
    b.background_color = face;
    b.color = text;
    let gap = LengthPercentageAuto::Px(4.0 * s.effective_zoom);
    if s.direction == lode_css::Direction::Rtl {
        b.margin.left = gap;
    } else {
        b.margin.right = gap;
    }
    b
}

/// The style of an anonymous block inside `style`'s box: inherited properties only, plus the
/// `text-overflow` of a block that clips (its lines are the anonymous block's lines).
#[inline(never)]
pub(crate) fn boxed_anonymous(style: &SharedStyle) -> SharedStyle {
    SharedStyle::derived(style, derive::ANONYMOUS, anonymous_style)
}

/// An anonymous block around `items` in the block `style`'s box (see [`group_from`]).
pub(crate) fn anonymous_block(style: &SharedStyle, items: Vec<InlineItem>) -> BoxNode {
    BoxNode {
        first_line: None,
        kind: BoxKind::AnonymousBlock,
        node: None,
        order: Default::default(),
        style: boxed_anonymous(style),
        content: BoxContent::Inline(items),
        extra: None,
        abs: Vec::new(),
        inline_relative: None,
    }
}

/// [`boxed_anonymous`], not shared.
#[inline(never)]
fn anonymous_style(style: &ComputedStyle) -> ComputedStyle {
    let mut s = ComputedStyle::inherit_from(style);
    if style.overflow_x != lode_css::Overflow::Visible {
        s.text_overflow = style.text_overflow.clone();
    }
    // A block's override and `plaintext` act on its inline content, which an anonymous block
    // holds (`embed` and `isolate` have no effect on a block's own content).
    if matches!(
        style.unicode_bidi,
        lode_css::UnicodeBidi::BidiOverride
            | lode_css::UnicodeBidi::IsolateOverride
            | lode_css::UnicodeBidi::Plaintext
    ) {
        s.unicode_bidi = style.unicode_bidi;
    }
    s
}

/// The marker `Open` item of the out-of-flow box number `abs` of a block with style `style`.
#[inline(never)]
fn marker_open(node: NodeId, style: &SharedStyle, abs: usize) -> InlineItem {
    InlineItem::Open(Box::new(OpenItem {
        node,
        style: boxed_inherit(style),
        alpha: 1.0,
        first_line: None,
        abs: Some(abs),
    }))
}

#[inline(never)]
fn boxed_inherit(style: &SharedStyle) -> SharedStyle {
    SharedStyle::derived(style, derive::INHERIT, ComputedStyle::inherit_from)
}

/// The style and the first-line style of the text children of one element (see
/// [`Builder::push_text`]).
type TextStyles = (SharedStyle, Option<SharedStyle>);

/// The style of a text item: inherited from its element, with the accumulated inline opacity.
#[inline(never)]
pub(crate) fn boxed_text_style(style: &ComputedStyle, alpha: f32) -> SharedStyle {
    SharedStyle::new(text_style(style, alpha))
}

/// [`boxed_text_style`] of a shared element style, derived from it (see
/// [`SharedStyle::derived`]): the text items of an element whose style is kept across passes
/// compare equal without a field comparison.
#[inline(never)]
fn shared_text_style(style: &SharedStyle, alpha: f32) -> SharedStyle {
    // The key: this function, and the opacity bits.
    SharedStyle::derived(style, derive::TEXT | u64::from(alpha.to_bits()), |s| {
        text_style(s, alpha)
    })
}

fn text_style(style: &ComputedStyle, alpha: f32) -> ComputedStyle {
    let mut s = ComputedStyle::inherit_from(style);
    s.opacity = alpha;
    // `initial-letter` is not inherited, but the text item of a `::first-letter` box must
    // keep the cap the pseudo-element's rule set (layout shapes and places it).
    s.initial_letter = style.initial_letter;
    s
}

/// Puts the inside marker `item` of the list item `b` at the start of its first line: of the
/// first in-flow block descendant reached through plain blocks (CSS 2.1 §12.5.1 puts the
/// marker in the first line box). Where the first child is a table, a flex container, an
/// atomic box or a block that is a scroll container, the marker gets an anonymous block before
/// that child (a line of its own: the simplification old browsers made for every block child).
/// An item without content gets a line holding only the marker. Iterative.
#[inline(never)]
fn insert_inside_marker(b: &mut BoxNode, item: InlineItem) {
    let mut cur = b;
    loop {
        if matches!(&cur.content, BoxContent::Blocks(b) if b.is_empty()) {
            cur.content = BoxContent::Inline(vec![item]);
            return;
        }
        match &mut cur.content {
            BoxContent::Inline(items) => {
                items.insert(0, item);
                return;
            }
            BoxContent::Blocks(blocks) => {
                let descend = blocks.first().is_some_and(|f| {
                    f.style.float == lode_css::Float::None
                        && (f.kind == BoxKind::AnonymousBlock
                            || f.kind == BoxKind::Block
                                && matches!(f.style.display, Display::Block | Display::ListItem)
                                && f.style.overflow_x == lode_css::Overflow::Visible
                                && f.style.overflow_y == lode_css::Overflow::Visible)
                });
                if !descend {
                    let style = boxed_anonymous(&cur.style);
                    blocks.insert(
                        0,
                        BoxNode {
                            first_line: None,
                            kind: BoxKind::AnonymousBlock,
                            node: None,
                            order: Default::default(),
                            style,
                            content: BoxContent::Inline(vec![item]),
                            extra: None,
                            abs: Vec::new(),
                            inline_relative: None,
                        },
                    );
                    // The in-flow blocks before an out-of-flow box now include this one.
                    for a in &mut cur.abs {
                        a.anchor += 1;
                    }
                    return;
                }
                let Some(first) = blocks.first_mut() else {
                    return;
                };
                cur = first;
            }
        }
    }
}

/// Turns a mixed child list into block content, wrapping inline runs in
/// anonymous blocks when there are block siblings. Out of line to keep the
/// recursive frames small.
fn group(
    mut children: Vec<Child>,
    style: &SharedStyle,
    doc: &Document,
) -> (BoxContent, Vec<AbsChild>) {
    group_from(&mut children, style, doc)
}

/// [`group`] that takes the children out of `children`, leaving the list empty (with its
/// allocation) for reuse.
#[inline(never)]
fn group_from(
    children: &mut Vec<Child>,
    style: &SharedStyle,
    doc: &Document,
) -> (BoxContent, Vec<AbsChild>) {
    let mut abs: Vec<AbsChild> = Vec::new();
    resolve_run_in(children, doc);
    if children.iter().any(|c| matches!(c, Child::Table(..))) {
        *children = wrap_in_tables(std::mem::take(children), style, doc);
    }
    if !style.writing_mode.is_vertical() {
        keep_floats_in_lines(children, doc);
    }
    if !children.iter().any(|c| matches!(c, Child::Block(_))) {
        let mut items = Vec::with_capacity(children.len());
        for c in children.drain(..) {
            match c {
                Child::Inline(i) => items.push(i),
                Child::Abs(mut node) => {
                    in_inline_content(&mut node, &items);
                    // A zero-width marker in the line records where the box would have been
                    // (the box's own static position, CSS 2.1 §10.6.4).
                    // A pseudo-element has no node of its own.
                    let el = node.node.unwrap_or(doc.root());
                    items.push(marker_open(el, style, abs.len()));
                    items.push(InlineItem::Close);
                    abs.push(AbsChild { anchor: 0, node });
                }
                Child::Block(_) | Child::Table(..) => {}
            }
        }
        return (BoxContent::Inline(items), abs);
    }
    // At most one box per block child and one anonymous block per inline run between them:
    // growing the vector would move the (large) boxes again at every doubling.
    let mut blocks = Vec::with_capacity({
        let (mut n, mut in_run) = (0, false);
        for c in children.iter() {
            match c {
                Child::Block(_) => (n, in_run) = (n + 1, false),
                Child::Inline(_) if !in_run => (n, in_run) = (n + 1, true),
                _ => {}
            }
        }
        n
    });
    let mut run: Vec<InlineItem> = Vec::new();
    // Out-of-flow boxes met while an inline run was pending: each has a marker in the run, and
    // belongs to the anonymous block the run becomes (its static position is on the line).
    let mut run_abs: Vec<BoxNode> = Vec::new();
    let continued = std::cell::Cell::new(MAX_CONTINUED);
    let flush = |run: &mut Vec<InlineItem>,
                 blocks: &mut Vec<BoxNode>,
                 abs: &mut Vec<AbsChild>,
                 run_abs: &mut Vec<BoxNode>| {
        let moved = std::mem::take(run_abs);
        if run.is_empty() {
            return;
        }
        let items = std::mem::take(run);
        let blank = blank_run(&items, doc);
        // The inline elements still open go on after the block.
        let mut left = continued.get();
        for i in open_items(&items) {
            if let InlineItem::Open(o) = &items[i]
                && o.abs.is_none()
                && left > 0
            {
                left -= 1;
                run.push(InlineItem::Open(Box::new(OpenItem {
                    node: o.node,
                    style: boxed_continued(&o.style),
                    alpha: o.alpha,
                    first_line: None,
                    abs: None,
                })));
            }
        }
        continued.set(left);
        if blank {
            // No anonymous block: the boxes sit where the next block would start.
            for node in moved {
                if crate::block::is_float(&node) {
                    blocks.push(node);
                    continue;
                }
                abs.push(AbsChild {
                    anchor: blocks.len(),
                    node,
                });
            }
            return;
        }
        blocks.push(BoxNode {
            first_line: None,
            kind: BoxKind::AnonymousBlock,
            node: None,
            order: Default::default(),
            style: boxed_anonymous(style),
            content: BoxContent::Inline(items),
            extra: None,
            abs: moved
                .into_iter()
                .map(|node| AbsChild { anchor: 0, node })
                .collect(),
            inline_relative: None,
        });
    };
    for c in children.drain(..) {
        match c {
            Child::Inline(i) => run.push(i),
            Child::Block(mut b) => {
                // A block hoisted out of `position: relative` inline content moves with it.
                b.inline_relative = open_relative_insets(&run);
                apply_inline_effects(&mut b, &run);
                flush(&mut run, &mut blocks, &mut abs, &mut run_abs);
                blocks.push(b);
            }
            // Does not split the inline run.
            Child::Abs(mut node) if !run.is_empty() => {
                in_inline_content(&mut node, &run);
                let el = node.node.unwrap_or(doc.root());
                run.push(marker_open(el, style, run_abs.len()));
                run.push(InlineItem::Close);
                run_abs.push(node);
            }
            Child::Abs(node) => abs.push(AbsChild {
                anchor: blocks.len(),
                node,
            }),
            // Wrapped before (see `wrap_in_tables`).
            Child::Table(..) => {}
        }
    }
    flush(&mut run, &mut blocks, &mut abs, &mut run_abs);
    (BoxContent::Blocks(blocks), abs)
}

/// Most inline elements that go on after a block inside them, in one block container (one element
/// counts once per block); past it their text goes on without their boxes.
const MAX_CONTINUED: usize = 1 << 16;

/// The style of the part of an inline element after a block inside it: its start edge is before
/// the block (CSS 2.1 §9.2.1.1).
#[inline(never)]
fn boxed_continued(style: &SharedStyle) -> SharedStyle {
    use lode_css::{LengthPercentage, LengthPercentageAuto, WritingMode};
    SharedStyle::derived(style, derive::CONTINUED, |s| {
        let mut s = s.clone();
        let rtl = s.direction == lode_css::Direction::Rtl;
        let zero = (LengthPercentageAuto::Px(0.0), LengthPercentage::Px(0.0));
        let (margin, padding, border) = if s.writing_mode == WritingMode::HorizontalTb {
            if rtl {
                (
                    &mut s.margin.right,
                    &mut s.padding.right,
                    &mut s.border_width.right,
                )
            } else {
                (
                    &mut s.margin.left,
                    &mut s.padding.left,
                    &mut s.border_width.left,
                )
            }
        } else if rtl {
            (
                &mut s.margin.bottom,
                &mut s.padding.bottom,
                &mut s.border_width.bottom,
            )
        } else {
            (
                &mut s.margin.top,
                &mut s.padding.top,
                &mut s.border_width.top,
            )
        };
        (*margin, *padding, *border) = (zero.0, zero.1, 0.0);
        s
    })
}

/// The indices of the `Open` items of `run` without their `Close`, outermost first.
fn open_items(run: &[InlineItem]) -> Vec<usize> {
    let mut open = Vec::new();
    for (i, item) in run.iter().enumerate() {
        match item {
            InlineItem::Open(_) => open.push(i),
            InlineItem::Close => {
                open.pop();
            }
            _ => {}
        }
    }
    open
}

/// Most floats of one block container that stay in the lines (see [`keep_floats_in_lines`]); the
/// others split its text into blocks.
const MAX_LINE_FLOATS: usize = crate::block::MAX_FLOATS;

/// Makes the floats that follow inline content part of it: they do not split the line they are in
/// (CSS 2.1 §9.5), so they become out-of-flow children with a marker, like absolutely positioned
/// ones. A float before the first content of the lines stays a block before them: it moves with
/// the margins that collapse there.
#[inline(never)]
fn keep_floats_in_lines(children: &mut [Child], doc: &Document) {
    let mut in_line = false;
    let mut left = MAX_LINE_FLOATS;
    let mut open = Vec::new();
    for c in children {
        match c {
            Child::Inline(i) => in_line |= !blank_in(i, &mut open, doc),
            Child::Block(b) if crate::block::is_float(b) => {
                if in_line && left > 0 {
                    left -= 1;
                    let Child::Block(b) = std::mem::replace(c, Child::Inline(InlineItem::Close))
                    else {
                        continue;
                    };
                    *c = Child::Abs(b);
                }
            }
            Child::Block(_) => in_line = false,
            Child::Abs(_) | Child::Table(..) => {}
        }
    }
}

/// A float in the inline content `run` moves with the `position: relative` elements around it.
#[inline(never)]
fn in_inline_content(b: &mut BoxNode, run: &[InlineItem]) {
    if crate::block::is_float(b) {
        b.inline_relative = open_relative_insets(run);
        apply_inline_effects(b, run);
    }
}

/// Resolves the `display: run-in` children of a block container (CSS Display 3 §5, following the
/// CSS 2 rule the tests use): a run-in box runs in when its next in-flow sibling, ignoring
/// collapsible white space and out-of-flow boxes, is a block box whose display is `block`,
/// `flow-root` or a list item, and the run-in's own contents are inline-only. It then becomes
/// inline content at the start of that block (with an inline box of its own when it has a border,
/// background, padding or margin). Every other run-in box lays out as a block. A run-in that is
/// itself followed by another run-in box does not run in: the second one may still run into the
/// block after it (the "run-in that has run in prevents running in" rule of the tests).
///
/// Deliberate deviations: the block formatting context of the following block does not stop the
/// run-in (the legacy rule in the tests, e.g. `overflow: scroll`), a run-in sequence is not
/// merged as a whole, and the run-in is inserted before the following block's `::before` content
/// rather than after it.
///
/// A run-in that runs in leaves a placeholder in `children`; the placeholders are all removed
/// in one pass at the end, so the work is linear in the number of children (removing each
/// run-in from the middle of the list shifted the rest, which was quadratic).
fn resolve_run_in(children: &mut Vec<Child>, doc: &Document) {
    // The indices of the run-ins that ran in, ascending.
    let mut ran_in = Vec::new();
    let mut i = 0;
    while i < children.len() {
        let run_in = matches!(
            &children[i],
            Child::Block(b)
                if b.style.display == Display::RunIn
                    && matches!(b.content, BoxContent::Inline(_))
        );
        if !run_in {
            i += 1;
            continue;
        }
        // The next in-flow sibling that is not collapsible white space or out of flow.
        let mut j = i + 1;
        while let Some(c) = children.get(j) {
            match c {
                Child::Inline(item) if is_collapsible_whitespace_item(item, doc) => j += 1,
                Child::Abs(_) => j += 1,
                _ => break,
            }
        }
        if !matches!(
            children.get(j),
            Some(Child::Block(b))
                if matches!(
                    b.style.display,
                    Display::Block
                        | Display::FlowRoot
                        | Display::ListItem
                        | Display::FlowRootListItem
                )
        ) {
            i += 1;
            continue;
        }
        let Some(slot) = children.get_mut(i) else {
            break;
        };
        let taken = std::mem::replace(slot, Child::Inline(InlineItem::Close));
        ran_in.push(i);
        let Child::Block(run_in) = taken else {
            i += 1;
            continue;
        };
        let target_index = j;
        let BoxContent::Inline(items) = run_in.content else {
            i += 1;
            continue;
        };
        let mut moved = Vec::with_capacity(items.len() + 2);
        let wrap = run_in.node.is_some() && has_inline_box(&run_in.style);
        if let (true, Some(node)) = (wrap, run_in.node) {
            moved.push(open_item(
                node,
                &run_in.style,
                run_in.style.opacity.clamp(0.0, 1.0),
                None,
            ));
        }
        moved.extend(items);
        if wrap {
            moved.push(InlineItem::Close);
        }
        let Child::Block(target) = &mut children[target_index] else {
            i += 1;
            continue;
        };
        if matches!(&target.content, BoxContent::Blocks(b) if !b.is_empty()) {
            // The block starts with a block child: the run-in gets an anonymous block of its
            // own before it, which holds the out-of-flow boxes anchored in it.
            blocks_insert_run_in(target, moved, run_in.abs);
        } else {
            // The marker items in `moved` index into `run_in.abs`; they now index the
            // target's list after its own out-of-flow boxes.
            let base = target.abs.len();
            if base != 0 {
                for item in &mut moved {
                    if let InlineItem::Open(o) = item
                        && let Some(k) = o.abs.as_mut()
                    {
                        *k += base;
                    }
                }
            }
            target.abs.extend(run_in.abs);
            if let BoxContent::Inline(target_items) = &mut target.content {
                target_items.splice(0..0, moved);
            } else {
                target.content = BoxContent::Inline(moved);
            }
        }
        i += 1;
    }
    if ran_in.is_empty() {
        return;
    }
    let mut ran_in = ran_in.into_iter().peekable();
    let mut index = 0;
    children.retain(|_| {
        let keep = ran_in.peek() != Some(&index);
        if !keep {
            ran_in.next();
        }
        index += 1;
        keep
    });
}

/// Puts the run-in inline items `moved` at the start of `target`'s block content as an
/// anonymous block, carrying the out-of-flow boxes `abs` that were anchored in them.
fn blocks_insert_run_in(target: &mut BoxNode, moved: Vec<InlineItem>, abs: Vec<AbsChild>) {
    let BoxContent::Blocks(blocks) = &mut target.content else {
        return;
    };
    // The target's out-of-flow anchors count the in-flow blocks before them: one more now.
    for a in &mut target.abs {
        a.anchor += 1;
    }
    let style = boxed_anonymous(&target.style);
    blocks.insert(
        0,
        BoxNode {
            first_line: None,
            kind: BoxKind::AnonymousBlock,
            node: None,
            order: Default::default(),
            style,
            content: BoxContent::Inline(moved),
            extra: None,
            abs,
            inline_relative: None,
        },
    );
}

/// The `inset` of every `position: relative` inline element still open at the end of the inline
/// run `run`, innermost first: the offsets a block hoisted out of the run moves by (CSS 2.1
/// §9.4.3, WPT `position-relative-001`). An `Open` item is a marker of an out-of-flow box when
/// it has an `abs` index; its style is not an element's.
fn open_relative_insets(
    run: &[InlineItem],
) -> Option<Box<[lode_css::Edges<lode_css::LengthPercentageAuto>]>> {
    let mut open: Vec<usize> = Vec::new();
    for (i, item) in run.iter().enumerate() {
        match item {
            InlineItem::Open(_) => open.push(i),
            InlineItem::Close => {
                open.pop();
            }
            _ => {}
        }
    }
    let mut insets: Vec<lode_css::Edges<lode_css::LengthPercentageAuto>> = open
        .into_iter()
        .filter_map(|i| match &run[i] {
            InlineItem::Open(o)
                if o.abs.is_none() && o.style.position == lode_css::Position::Relative =>
            {
                Some(o.style.inset.clone())
            }
            _ => None,
        })
        .collect();
    if insets.is_empty() {
        return None;
    }
    insets.reverse();
    Some(insets.into_boxed_slice())
}

/// Applies the `position` and `z-index` of the inline elements `b` was hoisted out of
/// (block-in-inline, see [`crate::box_gen::group`]) to `b`'s own box.
///
/// The outermost open `position: relative` inline element's `position` and `z-index` are the
/// ones the block container above it sees, so a block inside a positioned inline element joins
/// the stacking context of that element: it is given the element's position (its `inset` is
/// already applied through [`BoxNode::inline_relative`]) and `z-index`, which the painter places
/// in the z-order of the enclosing stacking context (CSS 2.1 Appendix E, step 9). This is only
/// done when the block is not positioned itself: its own box then keeps the properties it
/// declared. A block that kept `position: static` would paint below a positioned sibling that
/// the spec puts under it (WPT `zindex-affects-block-in-inline`).
fn apply_inline_effects(b: &mut BoxNode, run: &[InlineItem]) {
    let Some((position, z_index)) = open_positioned(run) else {
        return;
    };
    if b.style.position != lode_css::Position::Static {
        return;
    }
    b.style.position = position;
    b.style.z_index = z_index;
}

/// The `position` and `z-index` of the outermost inline element still open at the end of the
/// inline run `run`, when it is positioned. See [`apply_inline_effects`].
fn open_positioned(run: &[InlineItem]) -> Option<(lode_css::Position, Option<i32>)> {
    let mut open: Vec<usize> = Vec::new();
    for (i, item) in run.iter().enumerate() {
        match item {
            InlineItem::Open(_) => open.push(i),
            InlineItem::Close => {
                open.pop();
            }
            _ => {}
        }
    }
    // `open` is in tree order: the outermost element first.
    open.into_iter().find_map(|i| match &run[i] {
        // The marker of an out-of-flow box has no element of its own.
        InlineItem::Open(o)
            if o.abs.is_none() && o.style.position != lode_css::Position::Static =>
        {
            Some((o.style.position, o.style.z_index))
        }
        _ => None,
    })
}

/// Whether `item` is the text item of the `::before` or `::after` of `el` with style `ps` and
/// opacity `opacity` (see [`Builder::generated_text`]), which then gets the text `text`: the
/// text box generation computes now (the kept one may be of other counter values, quotes or
/// attributes; it is never compared).
fn same_generated_item(
    item: Option<&mut InlineItem>,
    el: NodeId,
    ps: &SharedStyle,
    text: &str,
    opacity: f32,
) -> bool {
    match item {
        Some(InlineItem::Text {
            node,
            style,
            generated: Some(g),
            first_line: None,
            ..
        }) if *node == el
            && style.opacity.to_bits() == opacity.to_bits()
            && style.origin().is_some_and(|o| SharedStyle::ptr_eq(o, ps)) =>
        {
            if **g != *text {
                *g = Arc::from(text);
            }
            true
        }
        _ => false,
    }
}

/// Whether `item` is generated text whose `content` is not only strings (its text is computed
/// again when its box is taken, see [`Builder::generated_text`], so it may be blank or not
/// then).
fn dynamic_generated(item: &InlineItem) -> bool {
    matches!(item, InlineItem::Text { generated: Some(_), style, .. }
        if style.origin().is_some_and(|o| !strings_only(o)))
}

/// Whether the `content` of the pseudo-element style `ps` is strings only (or none).
pub(crate) fn strings_only(ps: &ComputedStyle) -> bool {
    ps.content.as_ref().is_none_or(|c| {
        c.iter()
            .all(|i| matches!(i, lode_css::ContentItem::Text(_)))
    })
}

/// Whether the pseudo-element style `ps` changes the counter or quote state when its text is
/// computed: counter properties, or quotes in its `content` (only the walk of a kept root's own
/// inline content, in tree order, computes them, see [`crate::box_reuse`]).
pub(crate) fn order_dependent(ps: &ComputedStyle) -> bool {
    !ps.counter_reset.is_empty()
        || !ps.counter_increment.is_empty()
        || !ps.counter_set.is_empty()
        || has_quotes(ps)
}

/// Whether the `content` of the pseudo-element style `ps` has quotes.
pub(crate) fn has_quotes(ps: &ComputedStyle) -> bool {
    ps.content.as_ref().is_some_and(|c| {
        c.iter().any(|i| {
            matches!(
                i,
                lode_css::ContentItem::OpenQuote
                    | lode_css::ContentItem::CloseQuote
                    | lode_css::ContentItem::NoOpenQuote
                    | lode_css::ContentItem::NoCloseQuote
            )
        })
    })
}

/// Whether the inline item `i` leaves a run of such items blank: such a run between blocks gets
/// no anonymous block (see [`group_from`]).
///
/// The end edge of an inline element (`Close`) counts as blank: see [`blank_run`].
pub(crate) fn blank_item(i: &InlineItem, doc: &Document) -> bool {
    match i {
        InlineItem::Open(o) => o.abs.is_some() || !edges(o).0,
        InlineItem::Close => true,
        i => is_collapsible_whitespace_item(i, doc),
    }
}

/// [`blank_item`] for the items of a run in order; `open` holds whether the end edge of each open
/// element takes space.
fn blank_in(i: &InlineItem, open: &mut Vec<bool>, doc: &Document) -> bool {
    match i {
        InlineItem::Open(o) => {
            let (start, end) = if o.abs.is_some() {
                (false, false)
            } else {
                edges(o)
            };
            open.push(end);
            !start
        }
        InlineItem::Close => !open.pop().unwrap_or(false),
        i => is_collapsible_whitespace_item(i, doc),
    }
}

/// Whether the inline items `run` are blank ([`blank_item`]), with the end edges of the elements
/// that end in it.
pub(crate) fn blank_run(run: &[InlineItem], doc: &Document) -> bool {
    let mut open = Vec::new();
    run.iter().all(|i| blank_in(i, &mut open, doc))
}

/// Turns the pending text run of a flex container into an anonymous flex item.
fn flush_anonymous(
    run: &mut Vec<InlineItem>,
    items: &mut Vec<BoxNode>,
    style: &SharedStyle,
    doc: &Document,
) {
    if run.is_empty() {
        return;
    }
    let taken = std::mem::take(run);
    // White space alone is no item, whatever its `white-space` (CSS Flexbox 1 §4).
    if taken.iter().all(|i| is_table_blank_item(i, doc)) {
        return;
    }
    items.push(BoxNode {
        first_line: None,
        kind: BoxKind::AnonymousBlock,
        node: None,
        order: Default::default(),
        style: boxed_inherit(style),
        content: BoxContent::Inline(taken),
        extra: None,
        abs: Vec::new(),
        inline_relative: None,
    });
}

/// Whether the start and the end edge of the inline element `o` take space on a line: an edge with
/// margin, border or padding makes a line even without content (CSS 2.1 §9.4.2). A background, an
/// outline or edges above and below it do not. A run without content or such an edge generates no
/// anonymous block, so a block hoisted out of the element starts at its block container's content
/// edge (WPT `position-relative-001`).
fn edges(o: &OpenItem) -> (bool, bool) {
    let rtl = o.style.direction == lode_css::Direction::Rtl;
    let (start, end) = crate::inline::edge_widths(&o.style, 0.0, rtl);
    (start != 0.0, end != 0.0)
}

/// Whether an SVG element with `display: contents` hoists its contents (CSS Display 3
/// Appendix B.2): a renderable SVG container element (`g`, `a`, `switch`, a nested `svg`), an
/// SVG text content child (`tspan`, `textPath`), or `use`. Every other SVG element computes to
/// `display: none` instead: the `svg` element with CSS box layout (a child of an HTML element
/// or the document root), a `text` element (its contents cannot render outside a text
/// formatting context), shapes and the never-rendered containers (see
/// [`svg_never_rendered`]).
fn svg_contents_hoists(name: &str, parent_is_svg: bool) -> bool {
    match name {
        "g" | "a" | "switch" | "tspan" | "textPath" | "use" => true,
        "svg" => parent_is_svg,
        _ => false,
    }
}

/// SVG elements whose subtree is never rendered (the SVG rendering model): resource
/// containers and metadata. This filters the non-replaced SVG box tree:
/// these elements generate no box.
fn svg_never_rendered(name: &str) -> bool {
    matches!(
        name,
        "defs"
            | "symbol"
            | "clipPath"
            | "mask"
            | "pattern"
            | "marker"
            | "linearGradient"
            | "radialGradient"
            | "filter"
            | "metadata"
            | "title"
            | "desc"
            | "style"
            | "script"
            | "animate"
            | "animateMotion"
            | "animateTransform"
            | "set"
    )
}

fn is_collapsible_whitespace_item(item: &InlineItem, doc: &Document) -> bool {
    match item {
        InlineItem::Text {
            node,
            style,
            generated,
            ..
        } => {
            style.white_space_collapse == WhiteSpaceCollapse::Collapse
                && style.wraps()
                && match (generated, doc.data(*node)) {
                    (Some(t), _) => t.chars().all(is_collapsible_ws),
                    (None, NodeData::Text(t)) => t.chars().all(is_collapsible_ws),
                    _ => true,
                }
        }
        InlineItem::Open(_) | InlineItem::Close => true,
        InlineItem::LineBreak(_) | InlineItem::Atomic(_) => false,
    }
}

/// As [`is_collapsible_whitespace_item`] for the children of a table-internal box: text of white
/// space only is treated as `display: none` there whatever its `white-space` (CSS 2.1 §17.2.1
/// step 1, so also under `pre`, `pre-wrap` and `break-spaces`). So it is in flex and grid
/// containers.
fn is_table_blank_item(item: &InlineItem, doc: &Document) -> bool {
    match item {
        InlineItem::Text {
            node, generated, ..
        } => match (generated, doc.data(*node)) {
            (Some(t), _) => t.chars().all(is_collapsible_ws),
            (None, NodeData::Text(t)) => t.chars().all(is_collapsible_ws),
            _ => true,
        },
        i => is_collapsible_whitespace_item(i, doc),
    }
}

/// Which table-internal box's children [`fix_children`] is fixing up.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Level {
    /// Children of a table: captions and row groups.
    Table,
    /// Children of a row group: rows.
    Group,
    /// Children of a row: cells.
    Row,
}

/// Whether a box with `display` is a proper child at `level`.
fn is_proper(level: Level, display: Display) -> bool {
    match level {
        Level::Table => matches!(
            display,
            Display::TableCaption
                | Display::TableColumn
                | Display::TableColumnGroup
                | Display::TableRowGroup
                | Display::TableHeaderGroup
                | Display::TableFooterGroup
        ),
        Level::Group => display == Display::TableRow,
        Level::Row => display == Display::TableCell,
    }
}

/// An anonymous table-internal box with `display`, inheriting from `style`.
fn anonymous_table_box(
    display: Display,
    style: &SharedStyle,
    content: BoxContent,
    abs: Vec<AbsChild>,
) -> BoxNode {
    BoxNode {
        first_line: None,
        kind: BoxKind::AnonymousBlock,
        node: None,
        order: Default::default(),
        style: table_part_style(display, style),
        content,
        extra: None,
        abs,
        inline_relative: None,
    }
}

fn table_part_style(display: Display, style: &SharedStyle) -> SharedStyle {
    SharedStyle::derived(style, derive::TABLE_PART | display as u64, |s| {
        let mut s = ComputedStyle::inherit_from(s);
        s.display = display;
        s
    })
}

/// CSS 2.1 §17.2.1 stage 2 ("missing child wrappers") for the children of a table, row group or
/// row (`level`): proper children stay, every maximal run of the others is wrapped in one
/// anonymous box of the proper kind (a row group around rows around cells; a cell holds the run
/// as ordinary block content). A run of only collapsible white space generates nothing, and
/// out-of-flow boxes do not split a run.
#[inline(never)]
fn fix_children(
    level: Level,
    children: Vec<Child>,
    style: &SharedStyle,
    doc: &Document,
) -> (Vec<BoxNode>, Vec<AbsChild>) {
    let mut out: Vec<BoxNode> = Vec::new();
    let mut abs: Vec<AbsChild> = Vec::new();
    let mut run: Vec<Child> = Vec::new();
    for c in children {
        match c {
            // Columns only belong directly in a table; elsewhere they generate nothing.
            Child::Table(b, _) if level != Level::Table && is_column(b.style.display) => {}
            Child::Table(b, _) if is_proper(level, b.style.display) => {
                wrap_run(level, &mut run, &mut out, style, doc);
                out.push(b);
            }
            Child::Abs(node) => abs.push(AbsChild {
                anchor: out.len(),
                node,
            }),
            Child::Inline(i) if run.is_empty() && is_table_blank_item(&i, doc) => {}
            other => run.push(other),
        }
    }
    wrap_run(level, &mut run, &mut out, style, doc);
    (out, abs)
}

/// Wraps the pending run of improper children in the anonymous box `level` calls for.
#[inline(never)]
fn wrap_run(
    level: Level,
    run: &mut Vec<Child>,
    out: &mut Vec<BoxNode>,
    style: &SharedStyle,
    doc: &Document,
) {
    let all_blank = run
        .iter()
        .all(|c| matches!(c, Child::Inline(i) if is_table_blank_item(i, doc)));
    if run.is_empty() || all_blank {
        run.clear();
        return;
    }
    let taken = std::mem::take(run);
    out.push(match level {
        Level::Table => {
            let (rows, abs) = fix_children(Level::Group, taken, style, doc);
            anonymous_table_box(Display::TableRowGroup, style, BoxContent::Blocks(rows), abs)
        }
        Level::Group => {
            let (cells, abs) = fix_children(Level::Row, taken, style, doc);
            anonymous_table_box(Display::TableRow, style, BoxContent::Blocks(cells), abs)
        }
        Level::Row => {
            let cell_style = table_part_style(Display::TableCell, style);
            let (content, abs) = group(taken, &cell_style, doc);
            anonymous_table_box(Display::TableCell, style, content, abs)
        }
    });
}

/// CSS 2.1 §17.2.1 stage 3 ("missing parents"): every maximal run of table-internal boxes among
/// the children of a non-table box becomes the content of one anonymous table. White-space-only
/// text between them is dropped with the run; out-of-flow boxes do not split it (they are
/// emitted after the table). When the first box of the run is a child of an inline element
/// (its parent is an inline box) the table is an `inline-table`, an atomic inline in the line,
/// instead of a block that would split the line.
#[inline(never)]
fn wrap_in_tables(children: Vec<Child>, style: &SharedStyle, doc: &Document) -> Vec<Child> {
    let mut out: Vec<Child> = Vec::with_capacity(children.len());
    let mut run: Vec<Child> = Vec::new();
    let mut seen_internal = false;
    let mut run_inline = false;
    let flush = |run: &mut Vec<Child>, seen: &mut bool, out: &mut Vec<Child>, inline: bool| {
        if !*seen {
            // Only white space (and out-of-flow boxes) so far: nothing to wrap, keep it.
            out.append(run);
            return;
        }
        *seen = false;
        let mut kept: Vec<Child> = Vec::new();
        let mut content: Vec<Child> = Vec::new();
        let mut trailing = 0;
        // In a line the white space before the table stays outside it, like the white space after.
        let mut before: Vec<Child> = Vec::new();
        for c in std::mem::take(run) {
            match c {
                Child::Abs(_) => kept.push(c),
                Child::Table(..) => {
                    content.push(c);
                    trailing = content.len();
                }
                c if inline && trailing == 0 => before.push(c),
                c => content.push(c),
            }
        }
        out.extend(before);
        // White space after the last internal box stays outside the table.
        let after = content.split_off(trailing);
        let (mut boxes, abs) = fix_children(Level::Table, content, style, doc);
        order_table_children(&mut boxes);
        let mut table = anonymous_table_box(Display::Table, style, BoxContent::Blocks(boxes), abs);
        if style.border_collapse == BorderCollapse::Collapse {
            collapse_table(&mut table, doc);
        }
        if inline {
            table.kind = BoxKind::InlineBlock;
            table.style.display = Display::InlineTable;
            out.push(Child::Inline(InlineItem::Atomic(Box::new(AtomicItem {
                node: table,
                wrap: style.wraps(),
                intrinsic: Cell::new(None),
            }))));
        } else {
            out.push(Child::Block(table));
        }
        out.extend(kept);
        out.extend(after);
    };
    for c in children {
        match c {
            // A column outside a table generates nothing.
            Child::Table(ref b, _) if is_column(b.style.display) => {}
            Child::Table(_, inline) => {
                if !seen_internal {
                    run_inline = inline;
                }
                seen_internal = true;
                run.push(c);
            }
            Child::Abs(_) => run.push(c),
            Child::Inline(ref i) if is_table_blank_item(i, doc) => run.push(c),
            c => {
                flush(&mut run, &mut seen_internal, &mut out, run_inline);
                out.push(c);
            }
        }
    }
    flush(&mut run, &mut seen_internal, &mut out, run_inline);
    out
}

/// Puts a table's captions first (they render above the grid), then its first
/// `table-header-group`, the other row groups in tree order and the first `table-footer-group`
/// last (CSS 2.1 §17.2).
fn order_table_children(boxes: &mut Vec<BoxNode>) {
    let taken = std::mem::take(boxes);
    let mut captions = Vec::new();
    let mut header = None;
    let mut footer = None;
    let mut groups = Vec::new();
    for b in taken {
        match b.style.display {
            Display::TableCaption => captions.push(b),
            Display::TableHeaderGroup if header.is_none() => header = Some(b),
            Display::TableFooterGroup if footer.is_none() => footer = Some(b),
            _ => groups.push(b),
        }
    }
    boxes.extend(captions);
    boxes.extend(header);
    boxes.extend(groups);
    boxes.extend(footer);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(display: Display) -> SharedStyle {
        SharedStyle::new(ComputedStyle {
            display,
            ..ComputedStyle::default()
        })
    }

    fn block(style: &SharedStyle, content: BoxContent) -> BoxNode {
        BoxNode {
            kind: BoxKind::Block,
            node: None,
            order: Default::default(),
            style: style.clone(),
            content,
            first_line: None,
            extra: None,
            abs: Vec::new(),
            inline_relative: None,
        }
    }

    /// A run-in box with one inline item, a block with none, and an out-of-flow box.
    struct Kids {
        run_in: SharedStyle,
        block: SharedStyle,
    }

    impl Kids {
        fn new() -> Self {
            Kids {
                run_in: style(Display::RunIn),
                block: style(Display::Block),
            }
        }
        fn run_in(&self) -> Child {
            Child::Block(block(
                &self.run_in,
                BoxContent::Inline(vec![InlineItem::LineBreak(lode_css::Clear::None)]),
            ))
        }
        fn block(&self) -> Child {
            Child::Block(block(&self.block, BoxContent::Inline(Vec::new())))
        }
        fn abs(&self) -> Child {
            Child::Abs(block(&self.block, BoxContent::Inline(Vec::new())))
        }
    }

    /// `R` for a run-in box, `B` for a block, then the number of its inline items; `A` for an
    /// out-of-flow box.
    fn shape(children: &[Child]) -> Vec<String> {
        children
            .iter()
            .map(|c| match c {
                Child::Block(b) => {
                    let kind = if b.style.display == Display::RunIn {
                        "R"
                    } else {
                        "B"
                    };
                    let items = match &b.content {
                        BoxContent::Inline(i) => i.len(),
                        BoxContent::Blocks(_) => 99,
                    };
                    format!("{kind}{items}")
                }
                Child::Abs(_) => "A".into(),
                Child::Inline(_) => "I".into(),
                Child::Table(..) => "T".into(),
            })
            .collect()
    }

    #[test]
    fn run_ins_run_into_the_next_block_only() {
        let k = Kids::new();
        // A run-in runs into the next block, also past an out-of-flow box; one followed by
        // another run-in, or by nothing, stays a block.
        let mut c = vec![
            k.run_in(),
            k.block(),
            k.run_in(),
            k.run_in(),
            k.abs(),
            k.block(),
            k.block(),
            k.run_in(),
        ];
        resolve_run_in(&mut c, &Document::new());
        assert_eq!(shape(&c), ["B1", "R1", "A", "B1", "B0", "R1"]);
    }

    #[test]
    fn many_run_ins_resolve_in_linear_time() {
        // Each run-in that ran in used to be removed from the middle of the list, shifting all
        // the children after it: quadratic, minutes for this many. One pass now.
        let k = Kids::new();
        let n = 100_000;
        let mut c = Vec::with_capacity(2 * n);
        for _ in 0..n {
            c.push(k.run_in());
            c.push(k.block());
        }
        let start = std::time::Instant::now();
        resolve_run_in(&mut c, &Document::new());
        let e = start.elapsed();
        assert!(e < std::time::Duration::from_secs(10), "took {e:?}");
        assert_eq!(c.len(), n);
        assert!(shape(&c).iter().all(|s| s == "B1"));
    }
}
