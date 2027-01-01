//! Geometry and resolved style for script: the page lease and the two layout hosts behind
//! `Element.getBoundingClientRect()` and `window.getComputedStyle()` (the bindings are in
//! `lode_js::dom::cssom`; decision D16 and `docs/design/JS_GATE.md` describe the leases).
//!
//! # The page lease
//!
//! Script reads geometry and computed style synchronously, so a native call must be able to
//! restyle and lay out the page in the middle of a script. During a run the document is leased
//! into the context's cell (the document lease of [`crate::script`]); a second lease, the **page
//! lease**, moves the [`Page`] (without its document, which is in the cell) and a [`FlushEnv`]
//! into a [`PageHost`] that sits in the context's [`LayoutSlot`] for the run only. A query then
//! swaps the document back into the page, runs the same rendering update the view runs in `pump`
//! ([`crate::flush_page`]: mutation log, sheets, incremental restyle, layout, display list),
//! answers from the fresh styles and layout, and swaps the document out again. Outside a run
//! the slot is empty and a query throws `InvalidStateError`. Events the update would emit (title
//! changes, frame invalidation, blocked resources) are collected in the [`FlushEnv`] and
//! delivered to the view when the run ends; so are the console and error events of the script.
//!
//! [`View::run_in_page`] is the single entry that every run after the parse goes through (it
//! takes the script host and the document out of the page, fills the slot, runs the closure, and
//! puts everything back through a guard whose `Drop` also covers a panic); the parse itself uses
//! a [`ParseHost`] instead (there is no page yet), installed by `build_page`.
//!
//! # `getBoundingClientRect` rules
//!
//! CSS px relative to the viewport at the view's zoom and scroll position (the layout is in CSS px
//! already; the viewport scroll is subtracted, `position: fixed` boxes are not moved by it,
//! scrolled containers and sticky boxes are where they are painted).
//!
//! - An element with a box of its own (block, inline-block, flex, table, replaced ...): its border
//!   box.
//! - An inline element (no box of its own): its part of each line. The rectangle is as tall as
//!   the content area of the font (its ascent and descent), whatever the line height. One that
//!   the layout has no fragment of is the union of the text, the inline boxes, the atomic inline
//!   boxes and the blocks in it.
//! - An empty inline element and a `<br>`: a place without a width, where it is on its line.
//! - An element in an inline `<svg>`: the bounding box of its geometry (without strokes, markers
//!   and clipping), for `<g>`, `<use>` and the like that of what is in it. What a `<use>` takes
//!   from another file and `transform-box` do not count.
//! - `display: none`, `display: contents`, an element outside the document or in `<defs>`: all
//!   zeros.
//! - Transforms: the rectangle is the bounding box of the transformed border box (the transforms
//!   of the element and its ancestors, nested ones composed), a point or a line for `scale(0)`.
//! - `getClientRects` visits the same fragments, capped at 16,384 per call.
//! - Not supported: multicolumn fragmentation (the box is reported where it is
//!   laid out), `transform-box` other than the border box.
//!
//! # `GeometryUtils` rules
//!
//! `getBoxQuads` and the three `convert*FromNode` methods (CSSOM View 1 §11.1, bindings in
//! `lode_js::dom::geometry`) use the same fragments and transforms:
//!
//! - An element's own box returns one quad per box fragment in the requested border, margin,
//!   padding or content box; a fragmented inline element returns one quad per line, with the
//!   horizontal margins, borders and padding sliced to the first and last fragment.
//! - A `Text` node returns the fragments of its range (as `Range.getClientRects` does). Its
//!   coordinate space is the border box of its parent element; the text fragments are mapped
//!   into it through the parent's transform.
//! - A `Document` returns the layout viewport without the root's scrollbar gutters.
//! - An element in an inline `<svg>` returns its geometry bounding box; every box kind gives
//!   that box (a deliberate simplification: SVG has no CSS box model).
//! - A transform is applied corner by corner, so rotated quads keep their corners and `scale(0)`
//!   collapses to a point. A non-invertible matrix is treated as the identity when a conversion
//!   needs its inverse; non-finite corners are dropped.
//! - Boxless nodes (`display: none`, `display: contents`, `<defs>`, detached) return no quads
//!   and throw `NotFoundError` in a conversion.
//! - Conversions between documents follow the chain of same-origin container frames (at most 64
//!   documents up) to a common ancestor; documents without one throw `SecurityError`.
//! - Quads are capped at 16,384 per call, as `getClientRects`.
//! - Not supported: pseudo-element targets (no `CSSPseudoElement`), multicolumn fragmentation
//!   and `transform-box` other than the border box.
//!
//! # `getComputedStyle` rules
//!
//! The values are those of [`lode_css::computed_property_value`]: used values for `width`,
//! `height`, margins, paddings and the insets of positioned boxes when the element has its own
//! box, computed values otherwise; `::before`, `::after` and `::marker` read the generated box's
//! computed style (no used values); custom properties come from the cascade's maps. Used values
//! are unscaled by the element's effective zoom (CSS Viewport 1 §4.1). The geometry metrics
//! (`offset*`, `client*`, `scroll*`) are unscaled too, `offsetParent` stops at an ancestor
//! with a different effective zoom, and element scroll offsets are stored in layout px; the
//! `getBoundingClientRect`/`getClientRects` rectangles keep the scaled (zoomed) lengths.
//!
//! # While the page parses
//!
//! A script that runs during parsing has no page yet. [`ParseHost`] answers from a styled and
//! laid-out copy of the **partial document**: the user-agent sheet plus the `<style>` and `<link>`
//! sheets seen so far (see the `preload` module; not images: an `<img>` has no size) at the view's
//! viewport, with the page's fonts but no web fonts. The result is cached until the tree changes,
//! and then brought up to date like a page's (see [`update`]). That can take the whole partial
//! document, so the updates are capped: [`MAX_PARSE_LAYOUT_NODES`] nodes laid out in all, each
//! time at least [`MIN_PARSE_LAYOUT_NODES`]; one more throws `QuotaExceededError`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lode_css::{ComputedStyle, Display, Position, StyledDocument, UsedValues};
use lode_dom::{Document, NodeId, NodeMap};
use lode_js::dom::cssom::{CaretQuery, CaretUnit};
use lode_js::dom::windows::WindowId;
use lode_js::{
    BoxKind, Geometry, LayoutError, LayoutHost, NodeTransform, Pseudo, ScrollMargin, VisiblePart,
};
use lode_layout::{LayoutBox, LayoutTree, Point, Rect};
use lode_net::Csp;
use lode_paint::Matrix;
use lode_text::FontContext;

use crate::boxes::{Boxes, Line};
use crate::frame_script::FrameScript;
use crate::frames::FrameLayout;
use crate::frames::shared::Loans;
use crate::script::ScriptHost;
use crate::{FlushEnv, Page, View, ViewConfig};

/// Most nodes, summed over all layouts that scripts make the engine do while the page parses
/// (cached between changes), a page may have laid out; the next query throws
/// `QuotaExceededError`.
pub(crate) const MAX_PARSE_LAYOUT_NODES: usize = 4_000_000;
/// What a layout of a smaller document counts as: its sheets take time too.
pub(crate) const MIN_PARSE_LAYOUT_NODES: usize = 1000;

// ---- Answers from styles and layout ----

/// The element whose client and scroll sizes are the viewport's (CSSOM View 1 §6.1): the root
/// element, in quirks mode the `body`, unless that scrolls its own content.
fn viewport_element(doc: &Document, styles: &StyledDocument) -> Option<NodeId> {
    let root = doc.document_element();
    if !doc.quirks_mode() {
        return root;
    }
    let scrolls = |n: Option<NodeId>| {
        n.and_then(|n| styles.get(n))
            .is_some_and(|s| s.overflow_x != lode_css::Overflow::Visible)
    };
    doc.body().filter(|&b| !(scrolls(Some(b)) && scrolls(root)))
}

/// Up-to-date styles and layout of a document, and how the viewport is scrolled.
pub(crate) struct Snapshot<'a> {
    pub(crate) doc: &'a Document,
    pub(crate) styles: &'a StyledDocument,
    pub(crate) fonts: &'a FontContext,
    /// The layout as painted: scroll containers scrolled, sticky boxes placed.
    pub(crate) layout: &'a LayoutTree,
    /// Where the boxes of a node are in `layout`.
    pub(crate) boxes: &'a Boxes,
    pub(crate) scroll_x: f32,
    pub(crate) scroll_y: f32,
}

/// `[x, y, width, height]` of the border box of `node` in viewport px, `None` when it has no
/// box. `layout` has its containers scrolled, `boxes` is its index.
pub(crate) fn viewport_box(
    (doc, styles, fonts): (&Document, &StyledDocument, &FontContext),
    (layout, boxes): (&LayoutTree, &Boxes),
    (scroll_x, scroll_y): (f32, f32),
    node: NodeId,
) -> Option<[f64; 4]> {
    let snapshot = Snapshot {
        doc,
        styles,
        fonts,
        layout,
        boxes,
        scroll_x,
        scroll_y,
    };
    snapshot.laid_out(node, true)
}

/// Most boxes [`generated_near`] tells of.
const MAX_GENERATED_NEAR: u32 = 64;

/// Boxes like those of [`viewport_box`], the `::before` or `::after` `which` of `node` among them:
/// all in the box that it is in, for the layout does not tell which box is generated. `None` when
/// it can be elsewhere, or when they are many.
pub(crate) fn generated_near(
    (doc, styles, fonts): (&Document, &StyledDocument, &FontContext),
    (layout, boxes): (&LayoutTree, &Boxes),
    (scroll_x, scroll_y): (f32, f32),
    (node, which): (NodeId, lode_css::PseudoElement),
) -> Option<Vec<[f64; 4]>> {
    use lode_css::PseudoElement::{After, Before};
    let (own, generated) = (styles.get(node)?, styles.pseudo(node, which)?);
    // A box out of flow is in the box of what it is placed against.
    let inside = match generated.position {
        Position::Static | Position::Relative | Position::Sticky => true,
        Position::Absolute => own.position != Position::Static || own.has_transform(),
        Position::Fixed => false,
    };
    let first = boxes.first(layout, node)?;
    let end = boxes.end(layout, first);
    if !matches!(which, Before | After)
        || !inside
        || end - first > MAX_GENERATED_NEAR
        || boxes.outermost(layout, node).len() != 1
    {
        return None;
    }
    let snapshot = Snapshot {
        doc,
        styles,
        fonts,
        layout,
        boxes,
        scroll_x,
        scroll_y,
    };
    let rect = |at| {
        let p = snapshot.place(at, true)?;
        let r = (p.matrix).bounds_rect(lode_layout::placed(p.b, p.frame).border_box())?;
        Some([r.x, r.y, r.width, r.height].map(f64::from))
    };
    (first..end).map(rect).collect()
}

/// Where a box is, as the walks below see it.
struct Found<'a> {
    b: &'a LayoutBox,
    /// The document position of the content-box origin of the box's parent.
    frame: Point,
    /// The padding box of the box's containing block for out-of-flow boxes, and the content box
    /// of its parent, both in document px.
    cb: Rect,
    parent_content: Rect,
}

/// A box on the page.
struct PlacedBox<'a> {
    b: &'a LayoutBox,
    /// The document position of the content-box origin of the box's parent.
    frame: Point,
    /// Document px to viewport px.
    matrix: Matrix,
}

impl Snapshot<'_> {
    /// The first box generated by `node`, with what its used values need.
    fn find_box(&self, node: NodeId) -> Option<Found<'_>> {
        let icb = Rect {
            x: 0.0,
            y: 0.0,
            width: self.layout.viewport.width,
            height: self.layout.viewport.height,
        };
        let at = self.boxes.first(self.layout, node)?;
        // The frame of the next box on the path, its containing block unless it is fixed, and
        // the content box of its parent.
        let (mut frame, mut child_cb, mut parent_content) = (Point::default(), icb, icb);
        let mut found = None;
        for b in self.boxes.path(self.layout, at) {
            let cb = if found.is_some() && b.style.position == Position::Fixed {
                icb
            } else {
                child_cb
            };
            found = Some(Found {
                b,
                frame,
                cb,
                parent_content,
            });
            let placed = lode_layout::placed(b, frame);
            // The containing block of a child: this box's padding box if it is positioned.
            child_cb = if b.style.position == Position::Static {
                cb
            } else {
                placed.padding_box()
            };
            parent_content = placed.content;
            frame = lode_layout::content_origin(b, frame);
        }
        debug_assert!(found.as_ref().is_some_and(|f| f.b.node == Some(node)));
        found
    }

    /// The used values of `node`'s own box, if it has one. The layout stores lengths scaled
    /// by the effective zoom; CSSOM reports them unscaled (CSS Viewport 1 §4.1).
    fn used_values(&self, node: NodeId, style: &ComputedStyle) -> Option<UsedValues> {
        let f = self.find_box(node)?;
        let d = lode_layout::placed(f.b, f.frame);
        let z = zoom_factor(style.effective_zoom);
        let inv = |v: f32| v / z;
        let bb = d.border_box();
        let (width, height) = if style.box_sizing == lode_css::BoxSizing::BorderBox {
            (bb.width, bb.height)
        } else {
            (d.content.width, d.content.height)
        };
        let edges = |e: lode_layout::EdgeSizes| [e.top, e.right, e.bottom, e.left];
        let inset = match style.position {
            Position::Static => None,
            Position::Absolute | Position::Fixed => {
                let mb = d.margin_box();
                Some(
                    [
                        mb.y - f.cb.y,
                        (f.cb.x + f.cb.width) - (mb.x + mb.width),
                        (f.cb.y + f.cb.height) - (mb.y + mb.height),
                        mb.x - f.cb.x,
                    ]
                    .map(inv),
                )
            }
            Position::Relative | Position::Sticky => Some(
                relative_inset(&f.b.style, f.parent_content.width, f.parent_content.height)
                    .map(inv),
            ),
        };
        let mut used = UsedValues {
            width: inv(width),
            height: inv(height),
            border_box: (inv(bb.width), inv(bb.height)),
            margin: edges(d.margin).map(inv),
            padding: edges(d.padding).map(inv),
            inset,
        };
        if let lode_css::LengthPercentageAuto::Percent(own) = style.margin.right
            && matches!(style.position, Position::Static | Position::Relative)
        {
            used.margin[1] = inv(f.parent_content.width * own / 100.0);
        }
        used.keep_lengths(style);
        Some(used)
    }

    /// Whether the resolved value of `property` takes a layout to know.
    fn needs_layout(&self, node: NodeId, pseudo: Pseudo, property: &str) -> bool {
        // The used values of generated boxes are not shown.
        pseudo == Pseudo::None
            && reads_layout(property)
            && self.styles.get(node).is_some_and(|style| {
                !lode_css::has_no_box(style) && lode_css::needs_layout(style, property)
            })
            && !self.doc.flat_ancestors(node).any(|a| {
                let style = self.styles.get(a);
                style.is_some_and(|s| s.display == Display::None)
            })
    }

    /// `grid-template-columns` or `grid-template-rows` of a grid container with a box: the used
    /// sizes of its tracks (CSS Grid 1 §7.2.6), unless they are the parent grid's.
    fn used_tracks(&self, node: NodeId, style: &ComputedStyle, property: &str) -> Option<String> {
        let columns = match property {
            "grid-template-columns" => true,
            "grid-template-rows" => false,
            _ => return None,
        };
        if !matches!(style.display, Display::Grid | Display::InlineGrid) {
            return None;
        }
        let tracks = self.find_box(node)?.b.tracks.as_deref()?;
        let axis = if columns {
            tracks.columns.as_ref()
        } else {
            tracks.rows.as_ref()
        }?;
        let z = zoom_factor(style.effective_zoom);
        let sizes: Vec<f32> = axis.sizes.iter().map(|v| v / z).collect();
        Some(lode_css::used_grid_tracks(
            style,
            columns,
            &sizes,
            axis.lead,
            axis.repeats,
        ))
    }

    /// The resolved value of `property` for `node` (or its pseudo-element); `None` when there is
    /// no style (an element outside the tree, a pseudo-element the page does not expose).
    pub(crate) fn computed_value(
        &self,
        node: NodeId,
        pseudo: Pseudo,
        property: &str,
    ) -> Option<String> {
        let own = self.styles.get(node)?;
        let before = lode_css::PseudoElement::Before;
        let after = lode_css::PseudoElement::After;
        let style = match pseudo {
            Pseudo::None | Pseudo::Computed => Some(own),
            Pseudo::Before => self.styles.pseudo_or_boxless(node, before),
            Pseudo::After => self.styles.pseudo_or_boxless(node, after),
            Pseudo::Marker => (self.styles).pseudo(node, lode_css::PseudoElement::Marker),
            Pseudo::DetailsContent => {
                (self.styles).pseudo(node, lode_css::PseudoElement::DetailsContent)
            }
            Pseudo::Placeholder => self.styles.placeholder_style(node),
            Pseudo::FileSelectorButton => self.styles.file_selector_button_style(node),
            Pseudo::FirstLine | Pseudo::FirstLetter | Pseudo::Invalid => return None,
        };
        // No rule applies to it: what it inherits.
        let inherited;
        let style = match style {
            Some(style) => style,
            None => {
                inherited = lode_css::ComputedStyle::inherit_from(own);
                &inherited
            }
        };
        if property == "content"
            && matches!(pseudo, Pseudo::Before | Pseudo::After)
            && style.content.is_none()
        {
            return Some("none".into());
        }
        if property.starts_with("--") {
            // A pseudo-element has no custom property maps of its own here.
            return Some(if matches!(pseudo, Pseudo::None | Pseudo::Computed) {
                self.styles
                    .custom_property(node, property)
                    .unwrap_or_default()
            } else {
                String::new()
            });
        }
        if property == "display" && self.is_item(node, pseudo) {
            let mut item = style.clone();
            item.display = lode_css::blockified(style.display);
            return lode_css::computed_property_value(&item, property, None);
        }
        if pseudo == Pseudo::Computed {
            return Some(lode_css::computed_property_text(style, property).unwrap_or_default());
        }
        // The automatic minimum size is that of flex and grid items alone.
        let automatic = match property {
            "min-width" => Some(&style.min_width),
            "min-height" => Some(&style.min_height),
            _ => None,
        };
        let value = lode_css::computed_property_value(style, property, None);
        if automatic == Some(&lode_css::LengthPercentageAuto::Auto)
            && value.as_deref() == Some("auto")
            && (style.display == Display::None || !self.is_item(node, pseudo))
        {
            return Some("0px".into());
        }
        // Without that need the layout may be older than the styles.
        let laid_out = self.needs_layout(node, pseudo, property);
        if laid_out && let Some(tracks) = self.used_tracks(node, style, property) {
            return Some(tracks);
        }
        let used = laid_out.then(|| self.used_values(node, style)).flatten();
        Some(lode_css::computed_property_value(style, property, used.as_ref()).unwrap_or_default())
    }

    /// Whether the box of `node` (or of its `::before` / `::after`) is a child of a flex or grid
    /// container, past any `display: contents`.
    fn is_item(&self, node: NodeId, pseudo: Pseudo) -> bool {
        let mut at = match pseudo {
            Pseudo::None | Pseudo::Computed => self.doc.flat_parent(node),
            Pseudo::Before | Pseudo::After | Pseudo::DetailsContent => Some(node),
            _ => None,
        };
        while let Some(style) = at.and_then(|n| self.styles.get(n)) {
            if style.display != lode_css::Display::Contents {
                // The children of a `-webkit-box` stay as they are.
                return !style.webkit_box
                    && matches!(
                        lode_css::blockified(style.display),
                        lode_css::Display::Flex
                            | lode_css::Display::Grid
                            | lode_css::Display::GridLanes
                    );
            }
            at = at.and_then(|n| self.doc.flat_parent(n));
        }
        false
    }

    /// `[x, y, width, height]` of the border box of `node` in viewport CSS px (see the module
    /// documentation); zeros when it has no box.
    pub(crate) fn bounding_rect(&self, node: NodeId) -> [f64; 4] {
        self.bounds(node, true).unwrap_or_default()
    }

    fn bounds(&self, node: NodeId, viewport: bool) -> Option<[f64; 4]> {
        self.laid_out(node, viewport)
            .or_else(|| self.empty_place(node, viewport))
    }

    /// The union of the rectangles that the layout has for `node`.
    fn laid_out(&self, node: NodeId, viewport: bool) -> Option<[f64; 4]> {
        let mut union: Option<[f64; 4]> = None;
        self.visit_rects(node, viewport, |[x, y, w, h]| {
            union = Some(match union {
                None => [x, y, x + w, y + h],
                Some(u) => [u[0].min(x), u[1].min(y), u[2].max(x + w), u[3].max(y + h)],
            });
        });
        union.map(|[x0, y0, x1, y1]| [x0, y0, x1 - x0, y1 - y0])
    }

    /// The box of `node` in the viewport, including an SVG element's stroke, and what the
    /// padding boxes of the scrolling and clipping elements around it, up to `root`, leave of
    /// it. Each scroll container's clip is expanded by `scroll_margin` (top, right, bottom,
    /// left) before clipping, as IntersectionObserver `apply scroll margin to a scrollport`.
    pub(crate) fn visible_part(
        &self,
        node: NodeId,
        root: Option<NodeId>,
        scroll_margin: [ScrollMargin; 4],
    ) -> VisiblePart {
        let mut part = VisiblePart::default();
        let Some(rect) = self.visible_rect(node) else {
            return part;
        };
        (part.rect, part.rendered) = (rect, true);
        part.contained = root.is_none_or(|root| self.in_containing_block_chain(node, root));
        let page = self.doc.document_element();
        let mut around = self.doc.dom_parent(node);
        while let Some(id) = around.filter(|&id| Some(id) != root && Some(id) != page) {
            around = self.doc.dom_parent(id);
            // Most elements clip nothing, which their style tells without the way to their box.
            // Layout makes a table cell clip that is in a collapsed row or column.
            if self.styles.get(id).is_none_or(|s| {
                !(s.overflow_x.clips() || s.overflow_y.clips() || s.display == Display::TableCell)
            }) {
                continue;
            }
            let Some(f) = self.find_box(id) else {
                continue;
            };
            let style = &f.b.style;
            let clips = [style.overflow_x.clips(), style.overflow_y.clips()];
            if clips == [false; 2] {
                continue;
            }
            let d = lode_layout::placed(f.b, f.frame);
            let (port, (gl, gr)) = (d.padding_box(), lode_layout::container_gutter(style));
            let [x, y, ..] = self.bounding_rect(id);
            let zoom = f64::from(zoom_factor(style.effective_zoom));
            let mut left = x + f64::from(d.border.left);
            let mut top = y + f64::from(d.border.top);
            let mut right = left + f64::from((port.width - gl - gr).max(0.0));
            let mut bottom = top + f64::from(port.height);
            if style.overflow_x.is_scrollable() || style.overflow_y.is_scrollable() {
                let (w, h) = (right - left, bottom - top);
                let side = |i: usize, ref_len: f64| scroll_margin[i].resolve(ref_len) * zoom;
                let (mt, mr, mb, ml) = (side(0, h), side(1, w), side(2, h), side(3, w));
                left -= ml;
                right += mr;
                top -= mt;
                bottom += mb;
            }
            if clips[0] {
                part.clip[0] = part.clip[0].max(left);
                part.clip[2] = part.clip[2].min(right);
            }
            if clips[1] {
                part.clip[1] = part.clip[1].max(top);
                part.clip[3] = part.clip[3].min(bottom);
            }
        }
        part
    }

    /// The rectangle of `node` in the viewport; an SVG element's box includes its stroke.
    fn visible_rect(&self, node: NodeId) -> Option<[f64; 4]> {
        if self.styles.get(node).is_none_or(lode_css::has_no_box) {
            return None;
        }
        if !self.boxes.outermost(self.layout, node).is_empty() {
            return self.bounds(node, true);
        }
        if self
            .doc
            .element(node)
            .is_some_and(|e| e.namespace == lode_dom::Namespace::Svg)
        {
            let (svg, place) = self.shape_with(node, true)?;
            let &at = self.boxes.outermost(self.layout, svg).first()?;
            let p = self.place(at, true)?;
            let own = lode_layout::content_origin(p.b, p.frame);
            let [x, y, width, height] = place.bbox;
            let r = p
                .matrix
                .compose(Matrix::translate(own.x.into(), own.y.into()))
                .compose(Matrix::from_f32(place.matrix))
                .bounds_rect(Rect {
                    x,
                    y,
                    width,
                    height,
                })?;
            return Some([r.x, r.y, r.width, r.height].map(f64::from));
        }
        self.bounds(node, true)
    }

    /// Whether `node` is in `root`'s containing block chain (IntersectionObserver §3.2.4).
    fn in_containing_block_chain(&self, node: NodeId, root: NodeId) -> bool {
        let Some(at) = self.boxes.first(self.layout, node) else {
            // No box (an SVG shape, say): fall back to the DOM ancestry.
            return std::iter::successors(self.doc.flat_parent(node), |&n| self.doc.flat_parent(n))
                .any(|n| n == root);
        };
        let path: Vec<&LayoutBox> = self.boxes.path(self.layout, at).collect();
        let Some(ri) = path.iter().rposition(|b| b.node == Some(root)) else {
            return false;
        };
        let mut i = path.len() - 1;
        while i > ri {
            let b = path[i];
            let next = match b.style.position {
                Position::Fixed => path[..i]
                    .iter()
                    .rposition(|a| lode_layout::holds_fixed(a))
                    .filter(|&j| j >= ri),
                Position::Absolute => path[..i]
                    .iter()
                    .rposition(|a| {
                        a.style.position != Position::Static || lode_layout::holds_fixed(a)
                    })
                    .filter(|&j| j >= ri),
                Position::Static | Position::Relative | Position::Sticky => {
                    Some(i.saturating_sub(1))
                }
            };
            match next {
                Some(j) if j >= ri => i = j,
                _ => return false,
            }
        }
        true
    }

    // Layout omits spaces at soft wraps. Restore those gaps before
    // translating fragment-relative offsets to UTF-16 DOM positions.
    /// Every text run, and where the chars of those of `only` (of all without it) are in the data of
    /// their node.
    fn dom_runs(
        &self,
        only: Option<NodeId>,
    ) -> (Vec<crate::selection::Run<'_>>, Vec<crate::selection::Map>) {
        let runs = crate::selection::collect_runs(self.doc, self.styles, self.layout);
        let maps = crate::selection::maps(self.doc, self.styles, &runs, only);
        (runs, maps)
    }
    pub(crate) fn caret(&self, request: CaretQuery) -> Option<(NodeId, usize)> {
        use crate::selection::{boundaries, nearest_boundary, nearest_run, rendered, word_range};
        let (runs, maps) = self.dom_runs(None);
        let text = |n| match self.doc.data(n) {
            lode_dom::NodeData::Text(t) => Some(t.as_str()),
            _ => None,
        };
        let pos = |i: usize, at: usize| {
            let r = runs.get(i)?;
            Some((
                r.node,
                text(r.node)?
                    .chars()
                    .take(*maps[i].get(at.min(r.len))?)
                    .map(char::len_utf16)
                    .sum::<usize>(),
            ))
        };
        let hit = |i: usize, x: f32| {
            let r = runs.get(i)?;
            pos(i, nearest_boundary(&boundaries(r.frag), x - r.origin_x))
        };
        let CaretQuery::Move(node, off, forward, unit) = request else {
            let CaretQuery::Point(x, y) = request else {
                return None;
            };
            let vp = self.layout.viewport;
            if !(x >= 0. && y >= 0. && x < vp.width && y < vp.height) {
                return None;
            }
            let (x, y) = (x + self.scroll_x, y + self.scroll_y);
            let i = nearest_run(&runs, x, y, |_| true)?;
            let r = &runs[i];
            if y < r.line.y || y > r.line.y + r.line.height {
                return None;
            }
            return hit(i, x);
        };
        let t = text(node)?;
        let mut units = 0;
        let at = t
            .chars()
            .take_while(|c| {
                units += c.len_utf16();
                units <= off
            })
            .count();
        let i = runs.iter().zip(&maps).position(|(r, map)| {
            r.selectable
                && r.node == node
                && map.first().is_some_and(|&d| d <= at)
                && map.last().is_some_and(|&d| at <= d)
        })?;
        let r = &runs[i];
        let same = |j: usize| runs[j].block == r.block && runs[j].line_no == r.line_no;
        let step = |i: usize| {
            if forward {
                i.checked_add(1).filter(|&j| j < runs.len())
            } else {
                i.checked_sub(1)
            }
        };
        let next = |i| {
            std::iter::successors(step(i), move |&j| step(j))
                .filter(|&j| runs[j].selectable && runs[j].len != 0)
        };
        match unit {
            CaretUnit::LineBoundary => {
                let j = next(i).take_while(|&j| same(j)).last().unwrap_or(i);
                pos(j, if forward { runs[j].len } else { 0 })
            }
            CaretUnit::Line => {
                let x = r.origin_x + *boundaries(r.frag).get(rendered(&maps[i], at))?;
                let j = next(i).find(|&j| !same(j))?;
                let dest = &runs[j];
                let nearest = std::iter::once(j)
                    .chain(next(j).take_while(|&k| {
                        runs[k].block == dest.block && runs[k].line_no == dest.line_no
                    }))
                    .min_by(|&a, &b| {
                        let distance = |idx: usize| {
                            let v = &runs[idx];
                            (v.origin_x - x).max(x - v.origin_x - v.frag.width).max(0.)
                        };
                        distance(a).total_cmp(&distance(b))
                    })?;
                hit(nearest, x)
            }
            CaretUnit::Word | CaretUnit::Character => {
                let mut j = i;
                let mut ch = at;
                if at == maps[i][if forward { r.len } else { 0 }] {
                    j = next(i).next()?;
                    ch = *maps[j].get(if forward { 0 } else { runs[j].len })?;
                }
                let s = text(runs[j].node)?;
                let offset = if unit == CaretUnit::Word {
                    let (a, b) = word_range(s, if forward { ch } else { ch.saturating_sub(1) });
                    if forward { b } else { a }
                } else if forward {
                    ch + 1
                } else {
                    ch.saturating_sub(1)
                };
                Some((
                    runs[j].node,
                    s.chars().take(offset).map(char::len_utf16).sum(),
                ))
            }
        }
    }

    pub(crate) fn focus_shown(&self, node: NodeId) -> bool {
        crate::keyboard::shown(self.doc, self.styles, node)
    }

    pub(crate) fn rendered_text(&self, node: NodeId) -> Option<String> {
        crate::inner_text::inner_text(self.doc, self.styles, node)
    }

    pub(crate) fn text_rects(&self, node: NodeId, [start, end]: [usize; 2]) -> Vec<[f64; 4]> {
        let lode_dom::NodeData::Text(text) = self.doc.data(node) else {
            return Vec::new();
        };
        // The chars before `offset`; an offset inside a surrogate pair counts the whole char at the
        // end of a range and not at its start.
        let chars = |offset, whole: bool| {
            let mut n = 0;
            text.chars()
                .take_while(|c| {
                    let from = n;
                    n += c.len_utf16();
                    if whole { from < offset } else { n <= offset }
                })
                .count()
        };
        let (start, end) = (chars(start, false), chars(end, start != end));
        let (runs, maps) = self.dom_runs(Some(node));
        runs.into_iter()
            .zip(maps)
            .filter(|(_, map)| {
                map.first().is_some_and(|&d| d <= end) && map.last().is_some_and(|&d| d >= start)
            })
            .filter_map(|(r, map)| {
                let a = crate::selection::rendered(&map, start);
                let b = crate::selection::rendered(&map, end);
                if a == b && start != end {
                    return None;
                }
                let edges = crate::selection::boundaries(r.frag);
                let (x, y) = (*edges.get(a)?, *edges.get(b)?);
                let (above, below) = self.content_area(r.node);
                Some(
                    [
                        r.origin_x + x.min(y) - self.scroll_x,
                        r.baseline - above - self.scroll_y,
                        (y - x).abs(),
                        above + below,
                    ]
                    .map(f64::from),
                )
            })
            .take(16384)
            .collect()
    }

    pub(crate) fn client_rects(&self, node: NodeId) -> Vec<[f64; 4]> {
        let mut rects = Vec::new();
        self.visit_rects(node, true, |r| {
            if rects.len() < 16384 {
                rects.push(r)
            }
        });
        if rects.is_empty() {
            rects.extend(self.empty_place(node, true));
        }
        rects
    }

    /// `GeometryUtils`: the transform and box origin of an element, text node or document.
    pub(crate) fn geometry_transform(&self, node: NodeId, kind: BoxKind) -> NodeTransform {
        match self.doc.data(node) {
            lode_dom::NodeData::Document => NodeTransform {
                matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                origin: [0.0, 0.0],
                has_box: true,
            },
            lode_dom::NodeData::Text(_) => {
                let parent = self
                    .doc
                    .flat_parent(node)
                    .filter(|&p| self.doc.element(p).is_some());
                let Some(frag) = parent.and_then(|p| {
                    self.element_fragments(p, BoxKind::Border, 1)
                        .into_iter()
                        .next()
                }) else {
                    return NodeTransform::default();
                };
                let m = frag.matrix;
                NodeTransform {
                    matrix: [m.a, m.b, m.c, m.d, m.e, m.f],
                    origin: [0.0, 0.0],
                    has_box: true,
                }
            }
            lode_dom::NodeData::Element(_) => {
                match self.element_fragments(node, kind, 1).into_iter().next() {
                    Some(frag) => {
                        let m = frag.matrix;
                        NodeTransform {
                            matrix: [m.a, m.b, m.c, m.d, m.e, m.f],
                            origin: [f64::from(frag.rect.x), f64::from(frag.rect.y)],
                            has_box: true,
                        }
                    }
                    None => NodeTransform::default(),
                }
            }
            _ => NodeTransform::default(),
        }
    }

    /// `GeometryUtils`: the box fragments of a node as quads in viewport coordinates.
    pub(crate) fn box_quads(&self, node: NodeId, kind: BoxKind) -> Vec<[[f64; 2]; 4]> {
        match self.doc.data(node) {
            lode_dom::NodeData::Document => vec![rect_corners(self.document_rect())],
            lode_dom::NodeData::Text(text) => {
                let len: usize = text.chars().map(char::len_utf16).sum();
                self.text_rects(node, [0, len])
                    .into_iter()
                    .map(|[x, y, w, h]| [[x, y], [x + w, y], [x + w, y + h], [x, y + h]])
                    .take(16384)
                    .collect()
            }
            lode_dom::NodeData::Element(_) => self
                .element_fragments(node, kind, 16384)
                .into_iter()
                .filter_map(|frag| quad_of(frag.matrix, frag.rect))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The viewport rectangle of the document's layout viewport, without the root's scrollbar
    /// gutters (CSSOM View 1 §11.1: `Document.getBoxQuads`).
    fn document_rect(&self) -> Rect {
        let vp = self.layout.viewport;
        let root = self.doc.document_element();
        let [gl, gr, gt, gb] = root
            .and_then(|r| self.styles.get(r))
            .map_or([0.0; 4], lode_layout::scrollbar_gutters);
        Rect {
            x: 0.0,
            y: 0.0,
            width: (vp.width - gl - gr).max(0.0),
            height: (vp.height - gt - gb).max(0.0),
        }
    }

    /// The box fragments of an element: its own boxes, its geometry in an inline `<svg>`, or
    /// its inline fragments on the lines, each with a transform from fragment border-box local
    /// coordinates to the viewport.
    fn element_fragments(&self, node: NodeId, kind: BoxKind, limit: usize) -> Vec<BoxFragment> {
        if limit == 0 {
            return Vec::new();
        }
        let Some(style) = self.styles.get(node) else {
            return Vec::new();
        };
        if lode_css::has_no_box(style) {
            return Vec::new();
        }
        let mut out = Vec::new();
        let own = self.boxes.outermost(self.layout, node);
        if !own.is_empty() {
            for at in own {
                if out.len() >= limit {
                    break;
                }
                let Some(p) = self.place(at, true) else {
                    continue;
                };
                let d = lode_layout::placed(p.b, p.frame);
                let bb = d.border_box();
                let matrix = p
                    .matrix
                    .compose(Matrix::translate(f64::from(bb.x), f64::from(bb.y)));
                out.push(BoxFragment {
                    matrix,
                    rect: local_box_rect(&d, kind),
                });
            }
            return out;
        }
        if self
            .doc
            .element(node)
            .is_some_and(|e| e.namespace == lode_dom::Namespace::Svg)
        {
            if let Some((svg, place)) = self.shape(node)
                && let Some(&at) = self.boxes.outermost(self.layout, svg).first()
                && let Some(p) = self.place(at, true)
            {
                let own = lode_layout::content_origin(p.b, p.frame);
                let full = p
                    .matrix
                    .compose(Matrix::translate(own.x.into(), own.y.into()))
                    .compose(Matrix::from_f32(place.matrix));
                let [bx, by, bw, bh] = place.bbox;
                let matrix = full.compose(Matrix::translate(bx.into(), by.into()));
                out.push(BoxFragment {
                    matrix,
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: bw.max(0.0),
                        height: bh.max(0.0),
                    },
                });
            }
            return out;
        }
        // A fragmented inline element: one fragment per line it is on.
        let mut lines: Vec<Line> = self.boxes.lines(self.layout, node).to_vec();
        lines.sort_unstable();
        lines.dedup();
        let total = lines.len();
        for (i, Line { holder, line }) in lines.into_iter().enumerate() {
            if out.len() >= limit {
                break;
            }
            let Some(p) = self.place(holder, true) else {
                continue;
            };
            let Some(linebox) = p.b.lines.get(line as usize) else {
                continue;
            };
            let Some(ib) = linebox.inline_boxes.iter().find(|ib| ib.node == node) else {
                continue;
            };
            let own = lode_layout::content_origin(p.b, p.frame);
            let (x, y) = (own.x + ib.rect.x, own.y + ib.rect.y);
            let matrix = p
                .matrix
                .compose(Matrix::translate(f64::from(x), f64::from(y)));
            out.push(BoxFragment {
                matrix,
                rect: inline_box_rect(
                    style,
                    ib,
                    kind,
                    i == 0,
                    i + 1 == total,
                    p.b.dimensions.content.width,
                ),
            });
        }
        if !out.is_empty() {
            return out;
        }
        // No fragment of its own (a `<br>`, or an element on a line that shows nothing).
        let mut rects: Vec<Rect> = Vec::new();
        self.visit_rects(node, true, |[x, y, w, h]| {
            if rects.len() < limit {
                rects.push(Rect {
                    x: x as f32,
                    y: y as f32,
                    width: w as f32,
                    height: h as f32,
                });
            }
        });
        if rects.is_empty()
            && let Some([x, y, w, h]) = self.empty_place(node, true)
        {
            rects.push(Rect {
                x: x as f32,
                y: y as f32,
                width: w as f32,
                height: h as f32,
            });
        }
        for r in rects {
            out.push(BoxFragment {
                matrix: Matrix::translate(f64::from(r.x), f64::from(r.y)),
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: r.width,
                    height: r.height,
                },
            });
        }
        out
    }

    /// How far the content area of the text that is in the element around `node` reaches above
    /// and below its baseline.
    fn content_area(&self, node: NodeId) -> (f32, f32) {
        let style = std::iter::successors(self.doc.flat_parent(node), |&n| self.doc.flat_parent(n))
            .find_map(|n| self.styles.get(n));
        style.map_or((0.0, 0.0), |s| lode_layout::content_area(self.fonts, s))
    }

    /// Where the rendered inline element `node` is that the layout has nothing of (a `<br>`, or
    /// an element on a line that shows nothing): after what is before it in its parent, or at
    /// the start of the box around it.
    fn empty_place(&self, node: NodeId, viewport: bool) -> Option<[f64; 4]> {
        let display = self.styles.get(node)?.display;
        // A `<br>` is a line break whatever its `display`.
        let shown = self.doc.is_element(node, "br") && display != Display::None;
        if !(shown || display == Display::Inline)
            || (self.doc.element(node)?).namespace != lode_dom::Namespace::Html
        {
            return None;
        }
        let parent = self.doc.flat_parent(node)?;
        if self.doc.is_element(node, "br")
            && let Some(at) = self.break_place(node, viewport)
        {
            return Some(at);
        }
        if self.doc.is_element(node, "br")
            && let Some(before) = self.doc.flat_prev_sibling(node)
            && let Some([x, y, w, h]) = match self.doc.data(before) {
                lode_dom::NodeData::Text(_) => self.text_end(before, viewport),
                _ => self.laid_out(before, viewport),
            }
        {
            return Some([x + w, y, 0.0, h]);
        }
        let mut around = Some(parent);
        while let Some(n) = around {
            if self.styles.get(n)?.display == Display::None {
                return None;
            }
            if let Some(at) = self.boxes.first(self.layout, n) {
                let p = self.place(at, viewport)?;
                let own = lode_layout::content_origin(p.b, p.frame);
                let at = Rect {
                    x: own.x,
                    y: own.y,
                    ..Rect::default()
                };
                let r = p.matrix.bounds_rect(at)?;
                return Some([r.x, r.y, 0.0, 0.0].map(f64::from));
            }
            around = self.doc.flat_parent(n);
        }
        None
    }

    /// Where the `<br>` element `node` is that starts a line, being the first thing in its block
    /// or after other breaks.
    fn break_place(&self, node: NodeId, viewport: bool) -> Option<[f64; 4]> {
        let mut breaks = 0;
        let mut at = node;
        // What is before it: breaks, then the last line of a text or the start of the block.
        let (holder, line) = loop {
            let Some(before) = self.doc.flat_prev_sibling(at) else {
                let parent = self.doc.flat_parent(at)?;
                if self.styles.get(parent)?.display == Display::Inline {
                    at = parent;
                    continue;
                }
                break (self.boxes.first(self.layout, parent)?, breaks);
            };
            at = before;
            match self.doc.data(before) {
                lode_dom::NodeData::Element(e) if e.name == "br" => breaks += 1,
                // A float is beside the line and an out-of-flow box is not on it.
                lode_dom::NodeData::Element(_)
                    if self.styles.get(before).is_some_and(|s| {
                        s.float != lode_css::Float::None
                            || matches!(s.position, Position::Absolute | Position::Fixed)
                    }) => {}
                lode_dom::NodeData::Element(_) => return None,
                lode_dom::NodeData::Text(_) => match self.boxes.lines(self.layout, before).last() {
                    Some(_) if breaks == 0 => return None,
                    Some(l) => break (l.holder, l.line as usize + breaks),
                    None => {}
                },
                _ => {}
            }
            if breaks > 1024 {
                return None;
            }
        };
        let p = self.place(holder, viewport)?;
        let own = lode_layout::content_origin(p.b, p.frame);
        let line = p.b.lines.get(line).filter(|l| !l.vertical)?;
        let (above, below) = self.content_area(node);
        let r = p.matrix.bounds_rect(Rect {
            x: own.x + line.rect.x,
            y: own.y + line.baseline - above,
            width: 0.0,
            height: above + below,
        })?;
        Some([r.x, r.y, r.width, r.height].map(f64::from))
    }

    /// The rectangle of the last fragment of the text node `node`.
    fn text_end(&self, node: NodeId, viewport: bool) -> Option<[f64; 4]> {
        let &Line { holder, line } = self.boxes.lines(self.layout, node).last()?;
        let p = self.place(holder, viewport)?;
        let own = lode_layout::content_origin(p.b, p.frame);
        let line = p.b.lines.get(line as usize)?;
        let f = line.fragments.iter().rev().find(|f| f.node == node)?;
        let r = p.matrix.bounds_rect(self.text_rect(line, f, own))?;
        Some([r.x, r.y, r.width, r.height].map(f64::from))
    }

    /// The content area of the fragment `f` of `line`, in a box whose content is at `own`.
    fn text_rect(
        &self,
        line: &lode_layout::LineBox,
        f: &lode_layout::TextFragment,
        own: Point,
    ) -> Rect {
        if line.vertical {
            return Rect {
                x: own.x + line.rect.x,
                y: own.y + f.origin.y,
                width: line.rect.width,
                height: f.width,
            };
        }
        let (above, below) = self.content_area(f.node);
        Rect {
            x: own.x + f.origin.x,
            y: own.y + f.origin.y - above,
            width: f.width,
            height: above + below,
        }
    }

    fn visit_rects(&self, node: NodeId, viewport: bool, mut visit: impl FnMut([f64; 4])) {
        if self.styles.get(node).is_none_or(lode_css::has_no_box) {
            return;
        }
        let mut add = |r: Option<Rect>| {
            if let Some(r) = r {
                visit([r.x, r.y, r.width, r.height].map(f64::from));
            }
        };
        let own = self.boxes.outermost(self.layout, node);
        if !own.is_empty() {
            // The boxes are the answer: nothing below them counts.
            for at in own {
                if let Some(p) = self.place(at, viewport) {
                    let bb = lode_layout::placed(p.b, p.frame).border_box();
                    add(p.matrix.bounds_rect(bb));
                }
            }
            return;
        }
        if (self.doc.element(node)).is_some_and(|e| e.namespace == lode_dom::Namespace::Svg) {
            if let Some((svg, place)) = self.shape(node)
                && let Some(&at) = self.boxes.outermost(self.layout, svg).first()
                && let Some(p) = self.place(at, viewport)
            {
                let own = lode_layout::content_origin(p.b, p.frame);
                let [x, y, width, height] = place.bbox;
                add(p
                    .matrix
                    .compose(Matrix::translate(own.x.into(), own.y.into()))
                    .compose(Matrix::from_f32(place.matrix))
                    .bounds_rect(Rect {
                        x,
                        y,
                        width,
                        height,
                    }));
            }
            return;
        }
        // No box of its own: its fragments on the lines, or when it has none (nothing makes it
        // a box) the text and the inline boxes that are in it, and the blocks in it.
        let mut inside: Vec<NodeId> = self.doc.flat_descendants(node).collect();
        inside.sort_unstable();
        let is_inside = |n: &NodeId| inside.binary_search(n).is_ok();
        let mut lines: Vec<Line> = self.boxes.lines(self.layout, node).to_vec();
        let mut boxes: Vec<u32> = Vec::new();
        for &n in &inside {
            lines.extend(self.boxes.lines(self.layout, n));
            boxes.extend(self.boxes.all(self.layout, n));
        }
        boxes.sort_unstable();
        // What is in a box that is in the element is part of that box.
        let mut taken: Vec<(u32, u32)> = Vec::new();
        let mut blocks: Vec<u32> = Vec::new();
        for at in boxes {
            if taken.last().is_some_and(|&(_, past)| at < past) {
                continue;
            }
            taken.push((at, self.boxes.end(self.layout, at)));
            match self.boxes.atomic_line(self.layout, at) {
                Some(line) => lines.push(line),
                None => blocks.push(at),
            }
        }
        lines.sort_unstable();
        lines.dedup();
        let in_box = |at: u32| {
            let i = taken.partition_point(|&(from, _)| from <= at);
            i > 0 && at < taken[i - 1].1
        };
        let mut last: Option<(u32, PlacedBox<'_>)> = None;
        let mut blocks = blocks.into_iter().peekable();
        let block = |add: &mut dyn FnMut(Option<Rect>), at: u32| {
            let Some(p) = self.place(at, viewport) else {
                return;
            };
            let flows = p.b.style.float == lode_css::Float::None
                && !matches!(p.b.style.position, Position::Absolute | Position::Fixed);
            if flows {
                let bb = lode_layout::placed(p.b, p.frame).border_box();
                add(p.matrix.bounds_rect(bb));
            }
        };
        for Line { holder, line } in lines {
            while let Some(at) = blocks.next_if(|&at| at < holder) {
                block(&mut add, at);
            }
            if in_box(holder) {
                continue;
            }
            if last.as_ref().is_none_or(|(of, _)| *of != holder) {
                last = self.place(holder, viewport).map(|p| (holder, p));
            }
            let Some((_, p)) = &last else { continue };
            let Some(line) = p.b.lines.get(line as usize) else {
                continue;
            };
            let own = lode_layout::content_origin(p.b, p.frame);
            let boxed = |ib: &lode_layout::InlineBoxFragment| Rect {
                x: own.x + ib.rect.x,
                y: own.y + ib.rect.y,
                ..ib.rect
            };
            if let Some(ib) = line.inline_boxes.iter().find(|ib| ib.node == node) {
                add(p.matrix.bounds_rect(boxed(ib)));
                continue;
            }
            // From the first to the last thing in it on this line, as tall as its own font. The
            // baseline is that of the innermost inline box around it.
            let mut parts: Vec<Rect> = line
                .inline_boxes
                .iter()
                .filter(|ib| is_inside(&ib.node))
                .map(boxed)
                .collect();
            for f in line.fragments.iter().filter(|f| is_inside(&f.node)) {
                parts.push(self.text_rect(line, f, own));
            }
            for a in &line.atomics {
                if a.layout.node.is_some_and(|n| is_inside(&n)) {
                    parts.push(lode_layout::placed(&a.layout, own).margin_box());
                }
            }
            let Some(first) = parts.first().copied() else {
                continue;
            };
            let mut all = parts.iter().fold(first, |all, r| {
                let (x, y) = (all.x.min(r.x), all.y.min(r.y));
                Rect {
                    x,
                    y,
                    width: (all.x + all.width).max(r.x + r.width) - x,
                    height: (all.y + all.height).max(r.y + r.height) - y,
                }
            });
            if !line.vertical
                && let Some(style) = self.styles.get(node)
            {
                let around =
                    std::iter::successors(self.doc.flat_parent(node), |&n| self.doc.flat_parent(n))
                        .take_while(|&n| Some(n) != p.b.node)
                        .find_map(|n| {
                            let ib = line.inline_boxes.iter().find(|ib| ib.node == n)?;
                            Some(ib.rect.y + ib.above)
                        });
                let (above, below) = lode_layout::content_area(self.fonts, style);
                all.y = own.y + around.unwrap_or(line.baseline) - above;
                all.height = above + below;
            }
            add(p.matrix.bounds_rect(all));
        }
        for at in blocks {
            block(&mut add, at);
        }
    }

    /// Where the element `node` in an inline `<svg>` is in it, and the outermost `<svg>`, which
    /// has the box. `None` when it is not rendered itself (in `<defs>`, say).
    fn shape(&self, node: NodeId) -> Option<(NodeId, lode_svg::bounds::Place)> {
        self.shape_with(node, false)
    }

    /// Like [`Self::shape`], counting the strokes of shapes when `strokes` is true.
    fn shape_with(&self, node: NodeId, strokes: bool) -> Option<(NodeId, lode_svg::bounds::Place)> {
        let svg = std::iter::successors(Some(node), |&n| self.doc.flat_parent(n))
            .take_while(|&n| {
                (self.doc.element(n)).is_some_and(|e| e.namespace == lode_dom::Namespace::Svg)
            })
            .last()?;
        let cache = if strokes {
            &self.boxes.svgs_stroked
        } else {
            &self.boxes.svgs
        };
        let cached = cache
            .borrow()
            .get(&svg)
            .map(|shapes| shapes.get(&node).copied());
        if let Some(place) = cached {
            return Some((svg, place?));
        }
        let shapes = std::rc::Rc::new(self.shapes(svg, strokes).unwrap_or_default());
        let place = shapes.get(&node).copied();
        cache.borrow_mut().insert(svg, shapes);
        Some((svg, place?))
    }

    fn shapes(&self, svg: NodeId, strokes: bool) -> Option<crate::boxes::Shapes> {
        let &at = self.boxes.outermost(self.layout, svg).first()?;
        let content = self.place(at, false)?.b.dimensions.content;
        let ids = std::cell::OnceCell::<std::collections::HashMap<&str, NodeId>>::new();
        let by_id = |id: &str| {
            let ids = ids.get_or_init(|| {
                let mut ids = std::collections::HashMap::new();
                for n in self.doc.descendants(self.doc.root()) {
                    if let Some(id) = self.doc.element(n).and_then(|e| e.attr("id")) {
                        ids.entry(id).or_insert(n);
                    }
                }
                ids
            });
            ids.get(id).copied()
        };
        let (source, nodes) =
            lode_svg::inline::marked_source(self.doc, self.styles, svg, "", by_id, &|_| None)?;
        let places = lode_svg::bounds::places_with_strokes(
            &source,
            (content.width, content.height),
            strokes,
        )?;
        Some(
            places
                .into_iter()
                .filter_map(|(mark, place)| Some((*nodes.get(mark)?, place)))
                .collect(),
        )
    }

    /// The bounding box of the element `node` in an inline `<svg>` in its own coordinates.
    pub(crate) fn shape_box(&self, node: NodeId) -> Option<[f32; 4]> {
        Some(self.shape(node)?.1.bbox)
    }

    /// The shape `node` as SVG text with the geometry of its style.
    pub(crate) fn shape_source(&self, node: NodeId) -> Option<String> {
        lode_svg::inline::measured_source(self.doc, self.styles, node)
    }

    /// Box `at` of the index, where it is and how it is transformed (as in the viewport, or as
    /// in the document without its transforms).
    fn place(&self, at: u32, viewport: bool) -> Option<PlacedBox<'_>> {
        let mut frame = Point::default();
        let mut matrix = if viewport {
            Matrix::translate(-f64::from(self.scroll_x), -f64::from(self.scroll_y))
        } else {
            Matrix::IDENTITY
        };
        let mut found: Option<PlacedBox<'_>> = None;
        let mut held = false;
        for b in self.boxes.path(self.layout, at) {
            if let Some(parent) = &found {
                frame = lode_layout::content_origin(parent.b, parent.frame);
                held |= lode_layout::holds_fixed(parent.b);
            }
            // A fixed box is placed against the viewport and ignores the scroll, unless a box
            // around it holds it (one with a transform, for instance): it then moves with that.
            if b.style.position == Position::Fixed && !held {
                matrix = Matrix::IDENTITY;
            }
            if viewport && b.style.has_transform() {
                let bb = lode_layout::placed(b, frame).border_box();
                if let Some(t) = lode_paint::transform::measured_matrix(&b.style, bb) {
                    matrix = matrix.compose(t);
                }
            }
            found = Some(PlacedBox { b, frame, matrix });
        }
        found
    }

    /// Offset metrics use the original layout, independent of scrolling and transforms.
    pub(crate) fn auto_skipped(&self, id: NodeId) -> bool {
        self.find_box(id).is_some_and(|f| {
            lode_layout::skips_auto_contents(
                f.b,
                f.frame,
                Rect {
                    x: self.scroll_x,
                    y: self.scroll_y,
                    width: self.layout.viewport.width,
                    height: self.layout.viewport.height,
                },
            )
        })
    }

    pub(crate) fn geometry(
        &self,
        node: Option<NodeId>,
        container: Option<&lode_layout::ScrollContainer>,
        offset: (f32, f32),
        scrollable: bool,
    ) -> Geometry {
        let mut g = Geometry::default();
        let root = self.doc.document_element();
        let is_view = node.is_none() || node == viewport_element(self.doc, self.styles);
        if is_view {
            let vp = self.layout.viewport;
            // The root element's client width is the viewport's, less the scrollbar gutter
            // reserved on it (see `lode_layout::scrollbar_gutter`).
            let [gl, gr, gt, gb] = if node.is_some() {
                root.and_then(|r| self.styles.get(r))
                    .map_or([0.; 4], lode_layout::scrollbar_gutters)
            } else {
                [0.; 4]
            };
            g.client = [
                0.,
                0.,
                (vp.width - gl - gr).max(0.0),
                (vp.height - gt - gb).max(0.),
            ];
            g.scroll = [
                self.scroll_x,
                self.scroll_y,
                self.layout.document_width,
                self.layout.document_height,
            ];
        }
        let Some(id) = node else { return g };
        let Some(f) = self.find_box(id) else {
            // A line break has a rectangle but, as in browsers, no offsets.
            if let Some(style) = self.styles.get(id)
                && !self.doc.is_element(id, "br")
                && let Some(bounds) = self.bounds(id, false)
            {
                let z = zoom_factor(style.effective_zoom);
                g.zoom = z;
                let mut off = bounds.map(|v| v as f32);
                // As in browsers it starts where its first fragment does.
                let mut first = None;
                self.visit_rects(id, false, |r| {
                    first.get_or_insert(r);
                });
                if let Some([x, y, ..]) = first {
                    (off[0], off[1]) = (x as f32, y as f32);
                }
                self.offset_parent(id, style.position, z, &mut off, &mut g);
                g.offset = off.map(|v| v / z);
            }
            return g;
        };
        let d = lode_layout::placed(f.b, f.frame);
        let port = d.padding_box();
        let bb = d.border_box();
        let style = &f.b.style;
        let z = zoom_factor(style.effective_zoom);
        if !is_view || node.is_some() {
            g.zoom = z;
        }
        g.fixed = style.position == Position::Fixed;
        g.table = matches!(style.display, Display::Table | Display::InlineTable);
        g.scrolls = style.overflow_x.is_scrollable() || style.overflow_y.is_scrollable();
        if style.content_visibility == lode_css::ContentVisibility::Auto {
            g.auto_skipped = self.auto_skipped(id);
        }
        g.content = [
            d.padding.left / z,
            d.padding.top / z,
            d.content.width / z,
            d.content.height / z,
        ];
        if !is_view {
            // Only a scroll container reserves the gutter (the root's is on the viewport,
            // handled above); `overflow: visible` or `clip` reserves none.
            let [gl, gr, gt, gb] = lode_layout::container_gutters(style);
            g.client = [
                (d.border.left + gl) / z,
                (d.border.top + gt) / z,
                (port.width - gl - gr).max(0.0) / z,
                (port.height - gt - gb).max(0.) / z,
            ];
            g.clips = [style.overflow_x.clips(), style.overflow_y.clips()];
            g.scroll = [offset.0 / z, offset.1 / z, 0.0, 0.0];
            if scrollable {
                let area =
                    container.map_or_else(|| lode_layout::overflow_area(f.b, f.frame), |c| c.area);
                g.scroll[2..].copy_from_slice(&[area.width / z, area.height / z]);
            }
        }
        if is_view || node == root || node == self.doc.body() {
            g.offset = [0., 0., bb.width / z, bb.height / z];
            return g;
        }
        let mut off = [bb.x, bb.y, bb.width, bb.height];
        self.offset_parent(id, style.position, z, &mut off, &mut g);
        g.offset = off.map(|v| v / z);
        g
    }

    fn offset_parent(
        &self,
        id: NodeId,
        position: Position,
        zoom: f32,
        offset: &mut [f32; 4],
        g: &mut Geometry,
    ) {
        if position != Position::Fixed {
            let mut cur = self.doc.flat_parent(id);
            while let Some(p) = cur {
                let table = position == Position::Static
                    && self
                        .doc
                        .element(p)
                        .is_some_and(|e| matches!(e.name.as_str(), "td" | "th" | "table"));
                let style = self.styles.get(p);
                // A box in a shadow tree that the element is outside of (one it is slotted in)
                // stays that tree's secret: the search goes on around it.
                let hidden = self.doc.has_shadow_roots()
                    && !self.doc.is_inclusive_ancestor(self.doc.tree_root(p), id);
                let places = style.is_some_and(|s| {
                    s.position != Position::Static
                        || s.has_transform()
                        || s.perspective.is_some()
                        || zoom_factor(s.effective_zoom) != zoom
                });
                let body = Some(p) == self.doc.body();
                if !hidden
                    && (table || body || places)
                    && let Some(parent) = self.find_box(p)
                {
                    g.offset_parent = Some(p);
                    // As in browsers a body that places nothing is no origin: the document is.
                    if body && !places {
                        break;
                    }
                    let origin = lode_layout::placed(parent.b, parent.frame).padding_box();
                    offset[0] -= origin.x;
                    offset[1] -= origin.y;
                    break;
                }
                cur = self.doc.flat_parent(p);
            }
        }
    }
}

/// One box fragment of a `GeometryUtils` node.
struct BoxFragment {
    /// Fragment border-box local coordinates to viewport CSS px.
    matrix: Matrix,
    /// The requested CSS box in the fragment's border-box local coordinates.
    rect: Rect,
}

/// The local rectangle of the CSS box `kind` of an own layout box.
fn local_box_rect(d: &lode_layout::Dimensions, kind: BoxKind) -> Rect {
    let bb = d.border_box();
    match kind {
        BoxKind::Border => Rect {
            x: 0.0,
            y: 0.0,
            width: bb.width,
            height: bb.height,
        },
        BoxKind::Padding => {
            let p = d.padding_box();
            Rect {
                x: d.border.left,
                y: d.border.top,
                width: p.width,
                height: p.height,
            }
        }
        BoxKind::Content => Rect {
            x: d.border.left + d.padding.left,
            y: d.border.top + d.padding.top,
            width: d.content.width,
            height: d.content.height,
        },
        BoxKind::Margin => Rect {
            x: -d.margin.left,
            y: -d.margin.top,
            width: bb.width + d.margin.left + d.margin.right,
            height: bb.height + d.margin.top + d.margin.bottom,
        },
    }
}

/// The local rectangle of the CSS box `kind` of one inline fragment. Horizontal margins,
/// borders and padding apply only to the first / last fragment (CSS Fragmentation 3 §5.1), as
/// the inline layout already slices the borders.
fn inline_box_rect(
    style: &ComputedStyle,
    ib: &lode_layout::InlineBoxFragment,
    kind: BoxKind,
    first: bool,
    last: bool,
    base: f32,
) -> Rect {
    let (w, h) = (ib.rect.width, ib.rect.height);
    let z = zoom_factor(style.effective_zoom);
    let pad = |v: &lode_css::LengthPercentage| scaled_lp(v, base, z).max(0.0);
    match kind {
        BoxKind::Border => Rect {
            x: 0.0,
            y: 0.0,
            width: w,
            height: h,
        },
        BoxKind::Padding => {
            let b = &ib.border;
            Rect {
                x: b.left,
                y: b.top,
                width: (w - b.left - b.right).max(0.0),
                height: (h - b.top - b.bottom).max(0.0),
            }
        }
        BoxKind::Content => {
            let b = &ib.border;
            let pl = if first { pad(&style.padding.left) } else { 0.0 };
            let pr = if last { pad(&style.padding.right) } else { 0.0 };
            let pt = pad(&style.padding.top);
            let pb = pad(&style.padding.bottom);
            Rect {
                x: b.left + pl,
                y: b.top + pt,
                width: (w - b.left - b.right - pl - pr).max(0.0),
                height: (h - b.top - b.bottom - pt - pb).max(0.0),
            }
        }
        BoxKind::Margin => {
            let ml = if first {
                scaled_margin(&style.margin.left, base, z)
            } else {
                0.0
            };
            let mr = if last {
                scaled_margin(&style.margin.right, base, z)
            } else {
                0.0
            };
            let mt = scaled_margin(&style.margin.top, base, z);
            let mb = scaled_margin(&style.margin.bottom, base, z);
            Rect {
                x: -ml,
                y: -mt,
                width: (w + ml + mr).max(0.0),
                height: (h + mt + mb).max(0.0),
            }
        }
    }
}

/// `value` in layout px for a layout base size already multiplied by `zoom`.
fn scaled_lp(value: &lode_css::LengthPercentage, base: f32, zoom: f32) -> f32 {
    let z = if zoom > 0.0 && zoom.is_finite() {
        zoom
    } else {
        1.0
    };
    let unscaled = base / z;
    match *value {
        lode_css::LengthPercentage::Px(px) => px * z,
        lode_css::LengthPercentage::Percent(p) => p / 100.0 * base,
        lode_css::LengthPercentage::Calc(ref c) => c.resolve(unscaled) * z,
    }
}

fn scaled_margin(value: &lode_css::LengthPercentageAuto, base: f32, zoom: f32) -> f32 {
    use lode_css::LengthPercentageAuto as L;
    let z = if zoom > 0.0 && zoom.is_finite() {
        zoom
    } else {
        1.0
    };
    let unscaled = base / z;
    match *value {
        L::Px(px) => px * z,
        L::Percent(p) => p / 100.0 * base,
        L::Calc(ref c) => c.resolve(unscaled) * z,
        L::Auto | L::Anchor(_) | L::AnchorSize(_) => 0.0,
    }
}

fn rect_corners(r: Rect) -> [[f64; 2]; 4] {
    let (x, y) = (f64::from(r.x), f64::from(r.y));
    let (w, h) = (f64::from(r.width), f64::from(r.height));
    [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
}

fn quad_of(m: Matrix, r: Rect) -> Option<[[f64; 2]; 4]> {
    let mut out = [[0.0; 2]; 4];
    for (slot, [x, y]) in out.iter_mut().zip(rect_corners(r)) {
        let (qx, qy) = m.apply(x, y);
        if !qx.is_finite() || !qy.is_finite() {
            return None;
        }
        *slot = [qx, qy];
    }
    Some(out)
}

/// A finite positive effective zoom, else 1 (a zero zoom is treated as 1).
pub(crate) fn zoom_factor(z: f32) -> f32 {
    if z.is_finite() && z > 0.0 { z } else { 1.0 }
}

/// The used `top`, `right`, `bottom`, `left` of a relatively positioned (or sticky) box: the
/// computed offsets against the containing block's size, an `auto` side the negative of the
/// opposite one, and the second of two opposite offsets overruled (CSS Position 3 §3.4: the
/// start side wins, the end side is its negation).
fn relative_inset(style: &ComputedStyle, width: f32, height: f32) -> [f32; 4] {
    use lode_css::LengthPercentageAuto as L;
    fn fallback(f: &Option<L>, base: f32) -> Option<f32> {
        match f.as_ref()? {
            L::Px(p) => Some(*p),
            L::Percent(p) => Some(p / 100.0 * base),
            L::Calc(c) if c.has_anchors() => match c.resolve_with_fallbacks(Some(base)) {
                L::Px(p) => Some(p),
                L::Percent(p) => Some(p / 100.0 * base),
                L::Calc(c) => Some(c.resolve(base)),
                _ => None,
            },
            L::Calc(c) => Some(c.resolve(base)),
            L::Anchor(a) => fallback(&a.fallback, base),
            L::AnchorSize(a) => fallback(&a.fallback, base),
            L::Auto => None,
        }
    }
    let resolve = |v: L, base: f32| match v {
        L::Auto => None,
        L::Px(p) => Some(p),
        L::Percent(p) => Some(p / 100.0 * base),
        L::Calc(c) if c.has_anchors() => match c.resolve_with_fallbacks(Some(base)) {
            L::Px(p) => Some(p),
            L::Percent(p) => Some(p / 100.0 * base),
            L::Calc(c) => Some(c.resolve(base)),
            _ => None,
        },
        L::Calc(c) => Some(c.resolve(base)),
        // A relatively positioned box is not absolutely positioned: `anchor()` and
        // `anchor-size()` use their fallback, or are `auto`.
        L::Anchor(a) => fallback(&a.fallback, base),
        L::AnchorSize(a) => fallback(&a.fallback, base),
    };
    let pair = |start: L, end: L, base: f32| match (resolve(start, base), resolve(end, base)) {
        (Some(s), _) => (s, -s),
        (None, Some(e)) => (-e, e),
        (None, None) => (0.0, 0.0),
    };
    let (top, bottom) = pair(style.inset.top.clone(), style.inset.bottom.clone(), height);
    let (left, right) = pair(style.inset.left.clone(), style.inset.right.clone(), width);
    [top, right, bottom, left]
}

// ---- The page lease ----

type GeometryKey = (u64, u64, u64, [u32; 2]);

/// The page and the rendering environment of a script run, in the layout slot of the context.
pub(crate) struct PageHost {
    page: Box<Page>,
    env: FlushEnv,
    /// The scrolled and sticky tree, with the counters it was made at.
    tree: Option<(GeometryKey, LayoutTree)>,
}

/// The host in the slot is this handle, so that the run's guard can take the [`PageHost`] back
/// out when the run ends (a `Box<dyn LayoutHost>` cannot be downcast).
struct PageLease(Rc<RefCell<Option<PageHost>>>);

/// The real document in the page, for the time of a query.
struct Swap<'a>(&'a mut PageHost, &'a mut Document);

impl<'a> Swap<'a> {
    fn new(host: &'a mut PageHost, doc: &'a mut Document) -> Swap<'a> {
        std::mem::swap(&mut host.page.document, doc);
        Swap(host, doc)
    }
}

impl Drop for Swap<'_> {
    fn drop(&mut self) {
        std::mem::swap(&mut self.0.page.document, self.1);
    }
}

impl PageHost {
    /// Swaps the real document into the page, brings the page up to date (the rendering update
    /// of `pump`), runs `f` on it, and swaps the document out again, also when `f` panics.
    fn with_fresh_page<R>(&mut self, doc: &mut Document, f: impl FnOnce(&mut PageHost) -> R) -> R {
        let guard = Swap::new(self, doc);
        guard.0.env.styles_only = false;
        crate::flush_page(&mut guard.0.page, &mut guard.0.env, false);
        guard.0.refresh_tree();
        f(guard.0)
    }

    /// [`PageHost::with_fresh_page`] for what depends on the styles and not on the layout, which
    /// may be older than they are.
    /// `of`: the element whose styles these are, if they are of one alone.
    fn with_fresh_styles<R>(
        &mut self,
        doc: &mut Document,
        of: Option<NodeId>,
        f: impl FnOnce(&mut PageHost) -> R,
    ) -> R {
        let guard = Swap::new(self, doc);
        guard.0.env.styles_only = true;
        guard.0.env.styles_of = of;
        crate::flush_page(&mut guard.0.page, &mut guard.0.env, false);
        guard.0.env.styles_only = false;
        f(guard.0)
    }

    /// [`PageHost::with_fresh_page`] for what does not depend on styles or layout: only the
    /// document's changes are taken in, and the next rendering update still sees them.
    fn with_current_document<R>(
        &mut self,
        doc: &mut Document,
        f: impl FnOnce(&mut PageHost) -> R,
    ) -> R {
        let guard = Swap::new(self, doc);
        crate::take_in_changes(&mut guard.0.page, &mut guard.0.env);
        f(guard.0)
    }

    /// Rebuilds the cached scrolled/sticky tree when the layout or the scroll changed; a page
    /// with neither is answered from its own layout.
    fn refresh_tree(&mut self) {
        let p = &self.page;
        if p.offsets.is_empty() && !p.has_viewport_effects {
            self.tree = None;
            return;
        }
        let c = &self.env.counters;
        let key = (
            c.relayouts,
            c.paint_only_updates,
            c.restyles,
            [p.scroll_x.to_bits(), self.env.scroll_y.to_bits()],
        );
        if self.tree.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let scrolled =
            (!p.offsets.is_empty()).then(|| lode_layout::apply_scroll(&p.layout, &p.offsets));
        let tree = scrolled.as_ref().unwrap_or(&p.layout);
        let tree = if p.has_viewport_effects {
            lode_layout::apply_sticky(
                tree,
                Point {
                    x: p.scroll_x,
                    y: self.env.scroll_y,
                },
            )
        } else {
            tree.clone()
        };
        self.tree = Some((key, tree));
    }

    /// Makes the display list and the hit map that the flush left stale.
    fn fresh_paint(&mut self) {
        if self.page.needs_paint() {
            self.page.refresh_paint(self.env.scroll_y);
            self.env.counters.display_list_builds += 1;
            self.env.invalidate_frame(&self.page);
        }
    }

    fn snapshot(&self) -> Snapshot<'_> {
        Snapshot {
            doc: &self.page.document,
            styles: &self.page.styles,
            fonts: &self.page.fonts.ctx,
            layout: self.tree.as_ref().map_or(&self.page.layout, |(_, t)| t),
            boxes: &self.page.boxes,
            scroll_x: self.page.scroll_x,
            scroll_y: self.env.scroll_y,
        }
    }
}

impl Snapshot<'_> {
    pub(crate) fn hits(&self, map: &lode_paint::HitMap, x: f32, y: f32) -> Vec<NodeId> {
        let vp = self.layout.viewport;
        if !(x >= 0. && y >= 0. && x < vp.width && y < vp.height) {
            return vec![];
        }
        let mut seen = std::collections::HashSet::new();
        let mut result = Vec::new();
        let scroll = Point {
            x: self.scroll_x,
            y: self.scroll_y,
        };
        for id in map
            .hit_stack_scrolled(x + scroll.x, y + scroll.y, scroll)
            .into_iter()
            .chain(self.doc.document_element())
        {
            let mut node = Some(id);
            while let Some(n) = node {
                if self.doc.element(n).is_some() {
                    if !self.doc.inert(n) && seen.insert(n) {
                        result.push(n)
                    }
                    break;
                }
                node = self.doc.flat_parent(n);
            }
        }
        if result.is_empty()
            && let Some(m) = self.doc.modal()
        {
            result.push(m)
        }
        result
    }
}

impl LayoutHost for PageLease {
    fn property_registration(
        &mut self,
        doc: &mut Document,
        name: &str,
    ) -> Result<lode_css::PropertyRegistrations, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        let host = slot.as_mut().ok_or_else(gone)?;
        Ok(host.with_fresh_styles(doc, None, |h| {
            lode_css::property_registrations(h.page.author.iter(), name)
        }))
    }
    fn css_animations(
        &mut self,
        doc: &mut Document,
    ) -> Result<Vec<(NodeId, lode_dom::WebAnimation)>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_fresh_page(doc, |h| h.page.transitions.css_animations()))
    }
    fn font_rules(
        &mut self,
        doc: &mut Document,
    ) -> Result<Vec<lode_css::FontFaceRule>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        slot.as_mut().ok_or_else(gone)?.with_fresh_page(doc, |_| ());
        Ok(vec![])
    }
    fn image_status(
        &mut self,
        doc: &mut Document,
        id: NodeId,
    ) -> Result<Option<(String, u32, u32, bool)>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_current_document(doc, |h| h.page.images.script_status(id)))
    }
    fn canvas_image(
        &mut self,
        doc: &mut Document,
        id: NodeId,
    ) -> Result<Option<(std::sync::Arc<lode_image::DecodedImage>, bool)>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_current_document(doc, |h| h.page.images.canvas_source(id, &h.page.origin)))
    }
    fn link_sheet_text(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<std::sync::Arc<str>>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        let host = slot.as_mut().ok_or_else(gone)?;
        let text = |h: &mut PageHost| {
            let p = &h.page;
            p.sheet_cache
                .readable_link_text(&p.document, node, &p.base, &p.origin)
        };
        // A sheet that is here needs no rendering update, which only starts loads. A page may
        // read each of its sheets in the `load` event of the link.
        match host.with_current_document(doc, text) {
            Some(text) => Ok(Some(text)),
            None => Ok(host.with_fresh_page(doc, text)),
        }
    }
    fn set_link_sheet_text(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        text: std::sync::Arc<str>,
    ) -> Result<bool, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_current_document(doc, |h| {
                let p = &mut h.page;
                let taken =
                    p.sheet_cache
                        .set_link_text(&p.document, node, (&p.base, &p.origin), text);
                if taken {
                    p.dirty.sheets_changed();
                }
                taken
            }))
    }
    fn hits(&mut self, doc: &mut Document, x: f32, y: f32) -> Result<Vec<NodeId>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot.as_mut().ok_or_else(gone)?.with_fresh_page(doc, |h| {
            h.fresh_paint();
            h.snapshot().hits(&h.page.hit_map, x, y)
        }))
    }
    fn caret(
        &mut self,
        doc: &mut Document,
        request: CaretQuery,
    ) -> Result<Option<(NodeId, usize)>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_fresh_page(doc, |h| h.snapshot().caret(request)))
    }
    fn focus_shown(
        &mut self,
        doc: &mut Document,
        nodes: &[NodeId],
    ) -> Result<Vec<bool>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        let shown = |h: &mut PageHost| {
            let s = h.snapshot();
            nodes.iter().map(|&n| s.focus_shown(n)).collect()
        };
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_fresh_styles(doc, None, shown))
    }
    fn rendered_text(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<String>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_fresh_page(doc, |h| h.snapshot().rendered_text(node)))
    }
    fn text_rects(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        range: [usize; 2],
    ) -> Result<Vec<[f64; 4]>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_fresh_page(doc, |h| h.snapshot().text_rects(node, range)))
    }
    fn client_rects(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Vec<[f64; 4]>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_fresh_page(doc, |h| h.snapshot().client_rects(node)))
    }
    fn geometry_transform(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        kind: BoxKind,
    ) -> Result<NodeTransform, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_fresh_page(doc, |h| h.snapshot().geometry_transform(node, kind)))
    }
    fn box_quads(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        kind: BoxKind,
    ) -> Result<Vec<[[f64; 2]; 4]>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_fresh_page(doc, |h| h.snapshot().box_quads(node, kind)))
    }
    fn shape_box(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<[f32; 4]>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_fresh_page(doc, |h| h.snapshot().shape_box(node)))
    }
    fn shape_source(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<String>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot
            .as_mut()
            .ok_or_else(gone)?
            .with_fresh_page(doc, |h| h.snapshot().shape_source(node)))
    }
    fn geometry(
        &mut self,
        doc: &mut Document,
        node: Option<NodeId>,
        scrollable: bool,
    ) -> Result<Geometry, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot.as_mut().ok_or_else(gone)?.with_fresh_page(doc, |h| {
            let p = &h.page;
            let snap = Snapshot {
                layout: &p.layout,
                ..h.snapshot()
            };
            let mut geometry = snap.geometry(
                node,
                node.and_then(|id| p.scrollers.get(&id)),
                node.map(|id| p.offset(id)).unwrap_or_default(),
                scrollable,
            );
            if let Some(id) = node
                && h.tree.is_some()
                && p.styles
                    .get(id)
                    .is_some_and(|s| s.content_visibility == lode_css::ContentVisibility::Auto)
            {
                // Offsets are measured in the original layout, auto uses the scrolled one.
                geometry.auto_skipped = h.snapshot().auto_skipped(id);
            }
            geometry
        }))
    }
    fn visible_part(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        root: Option<NodeId>,
    ) -> Result<VisiblePart, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot.as_mut().ok_or_else(gone)?.with_fresh_page(doc, |h| {
            h.snapshot().visible_part(node, root, Default::default())
        }))
    }

    fn visible_part_with_scroll_margin(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        root: Option<NodeId>,
        scroll_margin: [ScrollMargin; 4],
    ) -> Result<VisiblePart, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        Ok(slot.as_mut().ok_or_else(gone)?.with_fresh_page(doc, |h| {
            h.snapshot().visible_part(node, root, scroll_margin)
        }))
    }
    fn scroll_to(
        &mut self,
        doc: &mut Document,
        node: Option<NodeId>,
        [x, y]: [f32; 2],
        behavior: Option<bool>,
        relative: bool,
    ) -> Result<(), LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        slot.as_mut().ok_or_else(gone)?.with_fresh_page(doc, |h| {
            let p = &mut h.page;
            let env = &mut h.env;
            let root = p.document.document_element();
            let viewport = node.is_none() || node == viewport_element(&p.document, &p.styles);
            let smooth = behavior.unwrap_or_else(|| {
                node.or(root)
                    .and_then(|n| p.styles.get(n))
                    .is_some_and(|s| s.smooth_scroll)
            });
            // Script scroll offsets are unscaled CSS px; the layout stores them scaled.
            let (tx, ty) = node
                .filter(|_| !viewport)
                .and_then(|id| p.styles.get(id))
                .map_or((x, y), |s| {
                    let z = zoom_factor(s.effective_zoom);
                    (x * z, y * z)
                });
            // A box's glide may go to a compositor (`View::set_compositor_glides`).
            let fits = node.filter(|_| !viewport).is_some_and(|id| {
                p.scrollers
                    .get(&id)
                    .is_some_and(|c| p.smooth.box_fits(id, p.offset(id), c.clamp((tx, ty))))
            });
            let fits = if viewport { tx == p.scroll_x } else { fits };
            if p.smooth
                .request(node.filter(|_| !viewport), smooth, (tx, ty), fits, relative)
            {
                env.invalidate_frame(p);
                return;
            }
            if let Some(id) = node.filter(|_| !viewport) {
                let old = p.offset(id);
                let now = if relative {
                    p.set_offset_relative(id, (tx, ty))
                } else {
                    p.set_offset(id, (tx, ty))
                };
                if now.is_none_or(|v| v == old) {
                    return;
                }
            } else {
                let old = (p.scroll_x, env.scroll_y);
                if x.is_finite() {
                    p.scroll_x = x.clamp(0., p.max_scroll_x())
                }
                if y.is_finite() {
                    env.scroll_y = y
                }
                env.clamp_scroll(p);
                let now = (p.scroll_x, env.scroll_y);
                if now == old {
                    return;
                }
                if relative {
                    crate::scroll::note_relative_scroll(&mut p.scroll_dirs, root, old, now);
                }
            }
            if p.author.iter().any(|s| s.has_scroll_state_queries()) {
                p.dirty.restyle_all();
            }
            if !viewport || p.paint_follows_scroll() {
                p.paint_stale = true;
                h.tree = None;
            } else {
                p.scrolled_bars(env.scroll_y);
            }
            env.invalidate_frame(p);
        });
        Ok(())
    }

    fn bounding_rect(&mut self, doc: &mut Document, node: NodeId) -> Result<[f64; 4], LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        let host = slot.as_mut().ok_or_else(gone)?;
        Ok(host.with_fresh_page(doc, |h| h.snapshot().bounding_rect(node)))
    }

    fn computed_value(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        pseudo: Pseudo,
        property: &str,
    ) -> Result<Option<String>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        let host = slot.as_mut().ok_or_else(gone)?;
        // The styles of an animation that nobody sees are older than the frame.
        let above = |n| n == node || doc.flat_ancestors(node).any(|a| a == n);
        for n in host.page.transitions.catch_up(above) {
            host.page.dirty.animate_element(doc, n);
        }
        let of = matches!(pseudo, Pseudo::None | Pseudo::Computed).then_some(node);
        let known = host.with_fresh_styles(doc, of, |h| {
            let page = h.snapshot();
            (!page.needs_layout(node, pseudo, property))
                .then(|| page.computed_value(node, pseudo, property))
        });
        Ok(match known {
            Some(value) => value,
            None => {
                host.with_fresh_page(doc, |h| h.snapshot().computed_value(node, pseudo, property))
            }
        })
    }
}

/// Whether the value of `property` can depend on the layout.
fn reads_layout(property: &str) -> bool {
    !property.starts_with("--") && lode_css::resolves_with_layout(property)
}

fn busy() -> LayoutError {
    LayoutError::Unavailable("the page is being updated by the host".into())
}

fn gone() -> LayoutError {
    LayoutError::Unavailable("the page is no longer available".into())
}

impl View {
    /// Runs `f` with the page's script host and its (real) document, with the page lease in the
    /// host's layout slot, so that script in `f` can read geometry and computed style. Returns
    /// `None` when there is no page or the page has no scripting. Afterwards the page is whole
    /// again whatever `f` did (also when it panics), the view's events include those of the
    /// rendering updates and of the script (console, errors), and `f`'s result is returned.
    ///
    /// This is the one entry for running script on a loaded page: everything that runs script
    /// after the parse (an evaluation, an event dispatch, a timer) goes through it.
    pub(crate) fn run_in_page<R>(
        &mut self,
        f: impl FnOnce(&mut ScriptHost, &mut Document) -> R,
    ) -> Option<R> {
        let mut page = self.page.take()?;
        let Some(host) = page.script.take() else {
            self.page = Some(page);
            return None;
        };
        // The frames whose documents the script can reach.
        let mut loans = Loans::default();
        if !page.subframes.is_empty()
            && let Some(agent) = &host.agent
        {
            let env = page.layout_env();
            loans = Loans::take(&mut page.subframes, agent, None, &env);
            loans.open(None);
        }
        page.frames_lent = !loans.is_empty();
        let slot = host.layout_slot();
        let doc = std::mem::replace(&mut page.document, Document::new());
        let mut env = self.take_flush_env();
        env.for_script = true;
        let lease = Rc::new(RefCell::new(Some(PageHost {
            page,
            env,
            tree: None,
        })));
        *slot.borrow_mut() = Some(Box::new(PageLease(lease.clone())));
        let mut run = Run {
            view: self,
            lease,
            host: Some(host),
            doc,
            lent: false,
            loans,
            runner: None,
        };
        // A panic inside the context (an engine bug the page reached) ends scripting for the
        // page, not the view: see `ScriptHost::guarded`.
        let result = run.host.as_mut()?.guarded(&mut run.doc, |host, doc| {
            let result = f(host, doc);
            host.schedule_inserted(doc);
            result
        });
        run.start_inserted();
        drop(run);
        // A pump paints what the script made stale. Without one the page is whole again now, but
        // for what has changed since.
        if self.anim_now.is_none()
            && let Some(page) = &mut self.page
            && page.needs_paint()
            && page.dirty.is_clean()
            && !page.document.has_pending_mutations()
        {
            page.refresh_paint(self.scroll_y);
            self.counters.display_list_builds += 1;
            self.invalidate_frame();
        }
        self.apply_script_history();
        result
    }

    /// Runs `f` with the script of the frame whose window is `window` and its document, like
    /// `frames::FrameDoc::lend`, with every other document that the script can reach lent to its
    /// own context: the frames of the same origin and the page, if that has it too (see the
    /// `frames::shared` module). `None` when there is no such frame, or it runs no scripts.
    pub(crate) fn run_in_shared_frame<R>(
        &mut self,
        window: WindowId,
        f: impl FnOnce(&mut FrameScript, &mut Document, &FrameLayout) -> R,
    ) -> Option<(R, bool)> {
        let page = self.page.as_mut()?;
        let agent = page.subframes.agent_of(window)?;
        let with_page = page.script.as_mut().is_some_and(|host| {
            let shares = host.agent.as_ref().is_some_and(|a| a.is(&agent));
            // The frame reaches the page's document whether the page has run a script or not.
            shares && !host.disabled && host.event_loop().is_some()
        });
        let layout_env = page.layout_env();
        let mut page = self.page.take()?;
        let mut host = page.script.take_if(|_| with_page);
        let mut loans = Loans::take(&mut page.subframes, &agent, Some(window), &layout_env);
        loans.open(Some(window));
        page.frames_lent = true;
        let mut waited = Default::default();
        if let Some(host) = &mut host {
            host.rest();
            waited = host.waiting();
            std::mem::swap(&mut *host.cell.borrow_mut(), &mut page.document);
        }
        let mut env = self.take_flush_env();
        env.for_script = true;
        let lease = Rc::new(RefCell::new(Some(PageHost {
            page,
            env,
            tree: None,
        })));
        if let Some(host) = &host {
            *host.layout_slot().borrow_mut() = Some(Box::new(PageLease(lease.clone())));
        }
        let mut run = Run {
            view: self,
            lease,
            doc: Document::new(),
            lent: host.is_some(),
            host,
            loans,
            runner: Some(window),
        };
        let result = run.loans.run(window, f);
        run.start_inserted();
        let changed = run.finish();
        let after = run.host.as_ref().map(ScriptHost::waiting);
        drop(run);
        if after.is_some_and(|after| after != waited)
            || (self.page.as_ref()).is_some_and(|p| p.document.has_pending_mutations())
        {
            self.wake();
        }
        self.apply_script_history();
        Some((result?, changed))
    }
}

/// The state of one [`View::run_in_page`] or [`View::run_in_shared_frame`]; puts everything back
/// when it drops.
struct Run<'v> {
    view: &'v mut View,
    lease: Rc<RefCell<Option<PageHost>>>,
    /// The page's; `None` if a frame runs that does not reach the page.
    host: Option<ScriptHost>,
    /// The page's document, if the page has a host.
    doc: Document,
    /// That is in the cell of the page's context, for the script of a frame.
    lent: bool,
    loans: Loans,
    /// The window of the frame that runs, if it is not the page.
    runner: Option<WindowId>,
}

impl Run<'_> {
    /// Takes the documents out of the contexts, and with that the page out of their reach.
    fn close(&mut self) {
        self.loans.close();
        if let Some(host) = &self.host {
            *host.layout_slot().borrow_mut() = None;
            if std::mem::take(&mut self.lent)
                && let Ok(mut cell) = host.cell.try_borrow_mut()
            {
                std::mem::swap(&mut *cell, &mut self.doc);
            }
        }
    }

    /// The script is done: starts the scripts that it inserted in documents of others.
    fn start_inserted(&mut self) {
        if self.runner.is_none() && self.loans.is_empty() {
            return;
        }
        self.close();
        if let Some(host) = &mut self.host {
            host.rest();
        }
        self.loans.start_inserted(self.runner);
        if let Some(host) = &mut self.host
            && host.wake()
            && self.runner.is_some()
            && self.doc.has_pending_mutations()
        {
            host.guarded(&mut self.doc, ScriptHost::schedule_inserted);
        }
    }

    /// Puts everything back; returns whether a frame changed. Nothing the second time.
    fn finish(&mut self) -> bool {
        self.close();
        let Some(PageHost { mut page, env, .. }) = self.lease.borrow_mut().take() else {
            return false;
        };
        let mut events = Vec::new();
        if let Some(mut host) = self.host.take() {
            page.document = std::mem::replace(&mut self.doc, Document::new());
            // It has the engine while no other document runs.
            host.wake();
            let own = host.take_events().into_iter();
            events.extend(own.map(|e| (page.url.clone(), e)));
            page.script = Some(host);
        }
        let left = std::mem::take(&mut self.loans).give_back(&mut page.subframes, self.runner);
        page.frames_lent = false;
        page.paint_stale |= left.changed | std::mem::take(&mut page.frames_missed);
        self.view.put_flush_env(env);
        self.view.page = Some(page);
        events.extend(left.events);
        self.view.frame_events(events);
        if left.work {
            self.view.wake();
        }
        left.changed
    }
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        self.finish();
    }
}

impl View {
    /// Automation counterpart of evaluate_script. Returns only a primitive
    /// string completion. A failed or disabled script returns None.
    #[doc(hidden)]
    pub fn evaluate_script_string(&mut self, source: &str) -> Option<String> {
        self.run_in_page(|host, doc| host.page_script_string(doc, source))
            .flatten()
    }

    /// Evaluates `source` as a classic script in the loaded page, like a console or an
    /// automation hook would (the page needs [`EngineConfig::scripting`](crate::EngineConfig)).
    /// The script's `console` output and errors arrive as events; the page is updated at the
    /// next [`View::pump`] or render, and geometry reads inside the script see the changes made
    /// before them (the forced flush). Returns whether a script ran: false when there is no
    /// page, scripting is off or ended for the page. Not part of the stable API: the embedding
    /// API for script (events, timers) is built on the same entry.
    #[doc(hidden)]
    pub fn evaluate_script(&mut self, source: &str) -> bool {
        self.run_in_page(|host, doc| host.run_page_script(doc, source))
            .unwrap_or(false)
    }
}

// ---- While the page parses ----

/// The layout host of scripts that run while the page parses: styles and layout of the partial
/// document, computed on demand and cached until it changes (see the module documentation).
pub(crate) struct ParseHost {
    faces: Vec<lode_css::FontFaceRule>,
    scroll: Rc<RefCell<ScrollState>>,
    fonts: Arc<FontContext>,
    viewport: ViewConfig,
    /// The view's CSS environment variables (`env()`).
    environment: lode_css::Environment,
    header_csp: Csp,
    nodes: usize,
    /// With the `<link>` sheets; `None` in tests.
    page_sheets: Option<Rc<RefCell<crate::preload::ParseSheets>>>,
    /// Text blocks that a later layout can use again.
    blocks: lode_layout::LayoutCache,
    /// The sheets of the last layout: the next one uses most of them again.
    known: lode_css::KnownSheets,
    sheets: Vec<lode_css::Stylesheet>,
    /// Distinct `@property` names registered by the sheets seen so far (at most
    /// `MAX_REGISTRATIONS`), for `CSS.registerProperty()` duplicate and cap checks.
    property_names: Vec<String>,
    /// What changed since `cache` was made.
    dirty: crate::dirty::DirtySet,
    /// Whether `cache` was made with the `style` attributes, which the policy can forbid.
    inline_styles: bool,
    cache: Option<(StyledDocument, LayoutTree, Boxes)>,
    /// The layout in `cache` is older than its styles.
    layout_waits: bool,
    /// The scroll offsets may be past the end of what is there now.
    unclamped: bool,
    /// Where the styles go in the end, for the page that is built then.
    left: Rc<RefCell<Option<ParseStyles>>>,
    /// The animations and transitions of the partial document, sampled for script reads while
    /// the page parses. A page gets its own when it is built; this one is only for the queries
    /// the parser's scripts make.
    transitions: lode_css::Transitions,
}

/// The styles that the last question of a script during the parse needed.
pub(crate) struct ParseStyles {
    styles: StyledDocument,
    dirty: crate::dirty::DirtySet,
    inline_styles: bool,
    /// The running transitions, CSS animations and their values from the script reads during
    /// parsing; the page continues with them.
    transitions: lode_css::Transitions,
}

impl ParseStyles {
    /// Takes in what the scripts and the build changed since.
    pub(crate) fn changed(&mut self, doc: &Document, batch: &lode_dom::MutationBatch) {
        self.dirty.absorb(doc, &self.styles, batch);
        self.transitions.note_mutations(batch);
    }

    /// The styles of the document as it is now and the animations that come with them, the
    /// styles `None` when they have to be computed from nothing. The arguments are those of
    /// [`lode_css::compute_styles_with_environment`].
    pub(crate) fn update(
        mut self,
        doc: &Document,
        sheets: &[&lode_css::Stylesheet],
        viewport: ViewConfig,
        fonts: &FontContext,
        environment: &lode_css::Environment,
        inline_styles: bool,
    ) -> (Option<StyledDocument>, lode_css::Transitions) {
        let transitions = std::mem::take(&mut self.transitions);
        if inline_styles != self.inline_styles {
            return (None, transitions);
        }
        let using = (fonts, viewport, environment);
        let styles = restyle(
            doc,
            sheets,
            using,
            &mut self.dirty,
            &mut self.styles,
            transitions.overrides(),
        )
        .map(|_| self.styles);
        (styles, transitions)
    }
}

impl Drop for ParseHost {
    fn drop(&mut self) {
        if let Some((styles, ..)) = self.cache.take() {
            *self.left.borrow_mut() = Some(ParseStyles {
                styles,
                dirty: std::mem::take(&mut self.dirty),
                inline_styles: self.inline_styles,
                transitions: std::mem::take(&mut self.transitions),
            });
        }
    }
}

impl ParseHost {
    pub(crate) fn new(
        fonts: Arc<FontContext>,
        viewport: ViewConfig,
        environment: lode_css::Environment,
        header_csp: Csp,
        scroll: Rc<RefCell<ScrollState>>,
        page_sheets: Option<Rc<RefCell<crate::preload::ParseSheets>>>,
        left: Rc<RefCell<Option<ParseStyles>>>,
    ) -> Self {
        ParseHost {
            left,
            page_sheets,
            blocks: lode_layout::LayoutCache::with_block_reuse(),
            faces: vec![],
            scroll,
            fonts,
            viewport,
            environment,
            header_csp,
            nodes: 0,
            known: lode_css::KnownSheets::default(),
            sheets: Vec::new(),
            property_names: Vec::new(),
            dirty: crate::dirty::DirtySet::default(),
            transitions: lode_css::Transitions::new(),
            inline_styles: true,
            cache: None,
            layout_waits: false,
            unclamped: false,
        }
    }

    /// Brings the cached styles and layout up to date with `doc`.
    fn refresh(&mut self, doc: &mut Document) -> Result<(), LayoutError> {
        self.refresh_styles(doc, true)?;
        if self.layout_waits
            && let Some((styles, layout, boxes)) = &mut self.cache
        {
            // Not for styles that depend on it: those never leave it waiting.
            *layout = lay_out(doc, styles, &self.fonts, self.viewport, &self.blocks);
            *boxes = Boxes::default();
            self.layout_waits = false;
        }
        if std::mem::take(&mut self.unclamped)
            && let Some((_, layout, _)) = &self.cache
        {
            self.scroll.borrow_mut().clamp(layout);
        }
        Ok(())
    }

    /// Brings the cached styles up to date with `doc`, and the layout with `with_layout`.
    /// Without, the layout may be left to wait.
    fn refresh_styles(&mut self, doc: &mut Document, with_layout: bool) -> Result<(), LayoutError> {
        // The parser builds the tree without a mutation log; turning it on here lets the next
        // query know whether anything changed since (a changed tree is logged, the log is
        // capped). The log is emptied again when the page is built.
        doc.enable_mutation_log();
        let arrived = (self.page_sheets.as_ref()).is_some_and(|s| s.borrow_mut().arrived());
        if self.cache.is_some() && !doc.has_pending_mutations() && !arrived {
            return Ok(());
        }
        let batch = doc.take_mutations();
        self.transitions.note_mutations(&batch);
        if let Some((styles, ..)) = &self.cache {
            self.dirty.absorb(doc, styles, &batch);
        }
        self.nodes += doc.live_count().max(MIN_PARSE_LAYOUT_NODES);
        if self.nodes > MAX_PARSE_LAYOUT_NODES {
            return Err(LayoutError::Quota(format!(
                "a page may make the engine lay out at most {MAX_PARSE_LAYOUT_NODES} nodes \
                 while it parses"
            )));
        }
        // The sheets so far, as the page's CSP so far allows them.
        let csp = crate::csp::csp_so_far(doc, &self.header_csp);
        crate::csp::apply_to_document(&csp, doc);
        let inline_styles = csp.allows_inline(lode_net::InlineStyle::Attribute);
        let shared = self.page_sheets.clone();
        let mut shared = shared.as_ref().map(|s| s.borrow_mut());
        let mut inline = Vec::new();
        let author = match shared.as_mut().and_then(|s| s.collect(doc, &csp)) {
            Some(author) => author,
            None => {
                inline.extend(lode_css::author_stylesheets_gated(
                    doc,
                    None,
                    |_| Vec::new(),
                    |_| Vec::new(),
                    |n| crate::csp::style_element_allowed(&csp, doc, n),
                    &self.known,
                ));
                crate::stylesheets::append_constructed(&mut inline, doc, None, &self.known);
                &inline[..]
            }
        };
        let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(author.iter());
        let mut seen = std::collections::HashSet::new();
        self.property_names.clear();
        for n in sheets.iter().flat_map(|s| s.property_names()) {
            if self.property_names.len() >= lode_css::MAX_REGISTRATIONS && !seen.contains(n) {
                continue;
            }
            if seen.insert(n.to_string()) {
                self.property_names.push(n.to_string());
            }
        }
        self.blocks.forget_nodes(&self.dirty.take_text());
        // What the scripts of a page change between two questions is little next to the page.
        let before = (self.cache.take()).filter(|_| inline_styles == self.inline_styles);
        let mut transitions = std::mem::take(&mut self.transitions);
        let updated = before.and_then(|(styles, layout, _)| {
            update(
                doc,
                &sheets,
                (&self.fonts, self.viewport, &self.environment, &self.blocks),
                &mut self.dirty,
                transitions.overrides(),
                (styles, layout, self.layout_waits),
                with_layout,
            )
        });
        let (mut styles, layout, mut waits) = updated.unwrap_or_else(|| {
            if !with_layout && !lode_css::needs_container_pass(doc, &sheets) {
                let styles = lode_css::compute_styles_again(
                    doc,
                    &sheets,
                    self.viewport.style_viewport(),
                    &lode_css::ContainerSizes::new(),
                    &crate::fonts::FontUnits::new(&self.fonts),
                    transitions.overrides(),
                    &self.environment,
                    &StyledDocument::new(0),
                );
                return (styles, no_layout(self.viewport), true);
            }
            let (styles, layout, _, _) = crate::style_and_layout_animated(
                doc,
                &sheets,
                &self.fonts,
                self.viewport.style_viewport(),
                self.environment,
                self.viewport.css_size(),
                None,
                (&self.blocks, &lode_layout::ImageMap::new()),
                crate::ScrollView::none(),
                crate::Anim::Fixed(transitions.overrides()),
            );
            (styles, layout, false)
        });
        // Web Animations and CSS animations are sampled at the document's current time (none
        // yet while the page parses: script animations are at the time the script gave them),
        // and the elements whose values changed are restyled before any read sees them.
        if transitions.needs_scan(&styles) {
            let inputs = crate::transitions::RestyleInputs {
                doc,
                sheets: &sheets,
                viewport: self.viewport.style_viewport(),
                fonts: &crate::fonts::FontUnits::new(&self.fonts),
                environment: self.environment,
            };
            match crate::transitions::settle(&inputs, &mut styles, &mut transitions, None) {
                crate::transitions::Settled::Unchanged => {}
                crate::transitions::Settled::Restyled(o) => {
                    waits |= o.kind >= lode_css::ChangeKind::Layout;
                }
                crate::transitions::Settled::RestyleAll => {
                    let sizes = styles.container_sizes().cloned().unwrap_or_default();
                    styles = lode_css::compute_styles_again(
                        doc,
                        &sheets,
                        self.viewport.style_viewport(),
                        &sizes,
                        &crate::fonts::FontUnits::new(&self.fonts),
                        transitions.overrides(),
                        &self.environment,
                        &styles,
                    );
                    waits = true;
                }
            }
        } else {
            transitions.clear_inserted();
        }
        self.transitions = transitions;
        self.layout_waits = waits;
        self.unclamped = true;
        self.dirty.clear();
        self.inline_styles = inline_styles;
        self.faces = author
            .iter()
            .flat_map(|s| {
                s.font_faces_with_environment(self.viewport.style_viewport(), &self.environment)
            })
            .take(crate::fonts::MAX_DECLARED_FACES)
            .cloned()
            .collect();
        self.sheets = inline;
        self.cache = Some((styles, layout, Boxes::default()));
        Ok(())
    }

    fn with_snapshot<R>(
        &mut self,
        doc: &mut Document,
        f: impl FnOnce(&Snapshot<'_>) -> R,
    ) -> Result<R, LayoutError> {
        self.refresh(doc)?;
        self.snapshot(doc, f)
    }

    /// `f` of the styles and the layout as they are.
    fn snapshot<R>(
        &self,
        doc: &Document,
        f: impl FnOnce(&Snapshot<'_>) -> R,
    ) -> Result<R, LayoutError> {
        let (styles, layout, boxes) = self.cache.as_ref().ok_or_else(gone)?;
        let scroll = self.scroll.borrow();
        let tree = (!scroll.offsets.is_empty())
            .then(|| lode_layout::apply_scroll(layout, &scroll.offsets));
        let snap = Snapshot {
            doc,
            styles,
            fonts: &self.fonts,
            layout: tree.as_ref().unwrap_or(layout),
            boxes,
            scroll_x: scroll.x,
            scroll_y: scroll.y,
        };
        Ok(f(&snap))
    }
}

/// Brings `styles` up to date with `doc`, given what changed. `None` when everything has to be
/// computed again.
fn restyle(
    doc: &Document,
    sheets: &[&lode_css::Stylesheet],
    (fonts, viewport, environment): (&FontContext, ViewConfig, &lode_css::Environment),
    dirty: &mut crate::dirty::DirtySet,
    styles: &mut StyledDocument,
    anim: &lode_css::Overrides,
) -> Option<lode_css::RestyleOutcome> {
    // The restyle finds out for itself which sheets are new.
    dirty.sheets_collected();
    if dirty.restyle_everything() {
        return None;
    }
    let outcome = lode_css::restyle_animated_with_environment(
        doc,
        sheets,
        viewport.style_viewport(),
        styles,
        &dirty.take_roots(),
        &crate::fonts::FontUnits::new(fonts),
        anim,
        environment,
    )?;
    // The first styles of the page are taken once it is built (see
    // `crate::transitions::first_styles`): a parse-time restyle keeps its before-change styles.
    Some(outcome)
}

/// The styles and layout of `doc`, given those from before the changes in `dirty`: what a
/// rendering update of a page does (see `flush_page_once`), without transitions, images and web
/// fonts, which there are none of yet. `None` when everything has to be made again. The flags:
/// whether the layout is older than its styles, and whether it has to be up to date.
fn update(
    doc: &Document,
    sheets: &[&lode_css::Stylesheet],
    (fonts, viewport, environment, blocks): (
        &FontContext,
        ViewConfig,
        &lode_css::Environment,
        &lode_layout::LayoutCache,
    ),
    dirty: &mut crate::dirty::DirtySet,
    anim: &lode_css::Overrides,
    (mut styles, mut layout, waits): (StyledDocument, LayoutTree, bool),
    with_layout: bool,
) -> Option<(StyledDocument, LayoutTree, bool)> {
    let outcome = restyle(
        doc,
        sheets,
        (fonts, viewport, environment),
        dirty,
        &mut styles,
        anim,
    )?;
    let kept = !waits
        && !dirty.needs_layout()
        && (outcome.kind == lode_css::ChangeKind::None
            || (outcome.kind < lode_css::ChangeKind::Layout
                && lode_layout::repaint_styles(&mut layout, doc, &styles, &outcome.painted)
                    .is_some()));
    if !kept && !with_layout && styles.container_sizes().is_none() {
        return Some((styles, layout, true));
    }
    if !kept {
        layout = lay_out(doc, &styles, fonts, viewport, blocks);
        if !crate::container_sizes_hold(doc, &styles, &layout, crate::ScrollView::none()) {
            return None;
        }
    }
    Some((styles, layout, false))
}

/// The layout of a document that is still being parsed: without images.
fn lay_out(
    doc: &Document,
    styles: &StyledDocument,
    fonts: &FontContext,
    viewport: ViewConfig,
    blocks: &lode_layout::LayoutCache,
) -> LayoutTree {
    let images = lode_layout::ImageMap::new();
    let size = viewport.css_size();
    lode_layout::layout_with_images(doc, styles, fonts, size, Some(blocks), &images).0
}

/// What stands for the layout of a document that has not been laid out.
fn no_layout(viewport: ViewConfig) -> LayoutTree {
    let size = viewport.css_size();
    LayoutTree {
        root: None,
        viewport: size,
        document_height: size.height,
        document_width: size.width,
        canvas_background: lode_css::Color::TRANSPARENT,
        scroll_offsets: NodeMap::default(),
        tree_order: lode_layout::TreeOrder::default(),
    }
}

/// During parsing this is transferred to the real page at commit. Afterwards
/// we compare the previous frame with the current one to coalesce scroll events.
#[derive(Default)]
pub(crate) struct ScrollState {
    pub(crate) smooth: crate::smooth::Scrolls,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) offsets: NodeMap<(f32, f32)>,
}

impl ScrollState {
    /// Whether anything is scrolled, or on its way.
    pub(crate) fn moved(&self) -> bool {
        self.x != 0.0 || self.y != 0.0 || !self.offsets.is_empty() || self.smooth.active()
    }

    /// Takes back what is scrolled past the end in another `layout`.
    fn clamp(&mut self, layout: &LayoutTree) {
        let (width, height) = (layout.viewport.width, layout.viewport.height);
        self.x = self
            .x
            .min(lode_layout::scroll_range(layout.document_width, width));
        self.y = self
            .y
            .min(lode_layout::scroll_range(layout.document_height, height));
        if !self.offsets.is_empty() {
            let containers = lode_layout::scroll_containers(layout).into_iter();
            let old = std::mem::take(&mut self.offsets);
            let kept = containers.filter_map(|c| Some((c.node, c.clamp(*old.get(&c.node)?))));
            self.offsets = kept.filter(|(_, off)| *off != (0.0, 0.0)).collect();
        }
    }
}

impl LayoutHost for ParseHost {
    fn property_registration(
        &mut self,
        doc: &mut Document,
        name: &str,
    ) -> Result<lode_css::PropertyRegistrations, LayoutError> {
        self.refresh_styles(doc, false)?;
        Ok(lode_css::PropertyRegistrations {
            registered: self.property_names.iter().any(|n| n == name),
            count: self.property_names.len(),
        })
    }
    fn font_rules(
        &mut self,
        doc: &mut Document,
    ) -> Result<Vec<lode_css::FontFaceRule>, LayoutError> {
        self.refresh_styles(doc, false)?;
        Ok(self.faces.clone())
    }
    fn css_animations(
        &mut self,
        doc: &mut Document,
    ) -> Result<Vec<(NodeId, lode_dom::WebAnimation)>, LayoutError> {
        self.refresh_styles(doc, false)?;
        Ok(self.transitions.css_animations())
    }
    fn hits(&mut self, doc: &mut Document, x: f32, y: f32) -> Result<Vec<NodeId>, LayoutError> {
        self.with_snapshot(doc, |s| {
            let (_, map) = lode_paint::build_display_list_with_hits(s.layout);
            s.hits(&map, x, y)
        })
    }
    fn caret(
        &mut self,
        doc: &mut Document,
        request: CaretQuery,
    ) -> Result<Option<(NodeId, usize)>, LayoutError> {
        self.with_snapshot(doc, |s| s.caret(request))
    }
    fn focus_shown(
        &mut self,
        doc: &mut Document,
        nodes: &[NodeId],
    ) -> Result<Vec<bool>, LayoutError> {
        self.with_snapshot(doc, |s| nodes.iter().map(|&n| s.focus_shown(n)).collect())
    }
    fn rendered_text(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<String>, LayoutError> {
        self.with_snapshot(doc, |s| s.rendered_text(node))
    }
    fn text_rects(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        range: [usize; 2],
    ) -> Result<Vec<[f64; 4]>, LayoutError> {
        self.with_snapshot(doc, |s| s.text_rects(node, range))
    }
    fn client_rects(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Vec<[f64; 4]>, LayoutError> {
        self.with_snapshot(doc, |s| s.client_rects(node))
    }
    fn geometry_transform(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        kind: BoxKind,
    ) -> Result<NodeTransform, LayoutError> {
        self.with_snapshot(doc, |s| s.geometry_transform(node, kind))
    }
    fn box_quads(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        kind: BoxKind,
    ) -> Result<Vec<[[f64; 2]; 4]>, LayoutError> {
        self.with_snapshot(doc, |s| s.box_quads(node, kind))
    }
    fn shape_box(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<[f32; 4]>, LayoutError> {
        self.with_snapshot(doc, |s| s.shape_box(node))
    }
    fn geometry(
        &mut self,
        doc: &mut Document,
        node: Option<NodeId>,
        scrollable: bool,
    ) -> Result<Geometry, LayoutError> {
        self.refresh(doc)?;
        let (styles, layout, boxes) = self.cache.as_ref().ok_or_else(gone)?;
        let scroll = self.scroll.borrow();
        let snap = Snapshot {
            doc,
            styles,
            fonts: &self.fonts,
            layout,
            boxes,
            scroll_x: scroll.x,
            scroll_y: scroll.y,
        };
        let c = node.filter(|_| scrollable).and_then(|id| {
            lode_layout::scroll_containers(layout)
                .into_iter()
                .find(|c| c.node == id)
        });
        Ok(snap.geometry(
            node,
            c.as_ref(),
            node.and_then(|n| scroll.offsets.get(&n).copied())
                .unwrap_or_default(),
            scrollable,
        ))
    }
    fn visible_part(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        root: Option<NodeId>,
    ) -> Result<VisiblePart, LayoutError> {
        self.with_snapshot(doc, |s| s.visible_part(node, root, Default::default()))
    }

    fn visible_part_with_scroll_margin(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        root: Option<NodeId>,
        scroll_margin: [ScrollMargin; 4],
    ) -> Result<VisiblePart, LayoutError> {
        self.with_snapshot(doc, |s| s.visible_part(node, root, scroll_margin))
    }
    fn scroll_to(
        &mut self,
        doc: &mut Document,
        node: Option<NodeId>,
        [x, y]: [f32; 2],
        behavior: Option<bool>,
        relative: bool,
    ) -> Result<(), LayoutError> {
        self.refresh(doc)?;
        let (styles, layout, _) = self.cache.as_ref().ok_or_else(gone)?;
        let mut scroll = self.scroll.borrow_mut();
        let root = doc.document_element();
        let viewport = node.is_none() || node == viewport_element(doc, styles);
        let smooth = behavior.unwrap_or_else(|| {
            node.or(root)
                .and_then(|n| styles.get(n))
                .is_some_and(|s| s.smooth_scroll)
        });
        // Script scroll offsets are unscaled CSS px; the layout stores them scaled.
        let (tx, ty) = node
            .filter(|_| !viewport)
            .and_then(|id| styles.get(id))
            .map_or((x, y), |s| {
                let z = zoom_factor(s.effective_zoom);
                (x * z, y * z)
            });
        if scroll.smooth.request(
            node.filter(|_| !viewport),
            smooth,
            (tx, ty),
            false,
            relative,
        ) {
            return Ok(());
        }
        if let Some(id) = node.filter(|_| !viewport) {
            if let Some(c) = lode_layout::scroll_containers(layout)
                .into_iter()
                .find(|c| c.node == id)
            {
                scroll.offsets.insert(id, c.clamp((tx, ty)));
            }
        } else {
            scroll.x = x.clamp(
                0.,
                lode_layout::scroll_range(layout.document_width, layout.viewport.width),
            );
            scroll.y = y.clamp(
                0.,
                lode_layout::scroll_range(layout.document_height, layout.viewport.height),
            );
        }
        Ok(())
    }

    fn bounding_rect(&mut self, doc: &mut Document, node: NodeId) -> Result<[f64; 4], LayoutError> {
        self.with_snapshot(doc, |s| s.bounding_rect(node))
    }

    fn computed_value(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        pseudo: Pseudo,
        property: &str,
    ) -> Result<Option<String>, LayoutError> {
        self.refresh_styles(doc, false)?;
        let known = self.snapshot(doc, |s| {
            (!s.needs_layout(node, pseudo, property))
                .then(|| s.computed_value(node, pseudo, property))
        })?;
        match known {
            Some(value) => Ok(value),
            None => self.with_snapshot(doc, |s| s.computed_value(node, pseudo, property)),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{AllowAll, Engine, EngineConfig, ViewConfig};

    fn big_stack(body: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(body)
            .expect("spawn")
            .join()
            .unwrap_or_else(|e| std::panic::resume_unwind(e));
    }

    #[test]
    fn a_panic_inside_a_run_leaves_the_page_whole_and_ends_its_scripting() {
        big_stack(|| {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..Default::default()
            });
            let mut v = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
            let url = url::Url::parse("https://a.test/").unwrap();
            v.load_html(
                "<title>t</title><p id=a>x</p><script>var n = 1;</script>",
                url,
            );
            v.drain_events();
            // The panic does not leave the run (`ScriptHost::guarded`).
            let r = v.run_in_page(|_, doc| {
                assert!(doc.len() > 3, "the real document is lent");
                panic!("boom");
            });
            assert!(r.is_none());
            // The page, its document, its script host and the lease are all back.
            assert_eq!(v.title().as_deref(), Some("t"));
            let page = v.page.as_ref().expect("page restored");
            assert!(page.script.is_some(), "script host restored");
            assert!(page.document.len() > 3, "document restored");
            let slot = page.script.as_ref().unwrap().layout_slot();
            assert!(slot.borrow().is_none(), "the lease is closed");
            // The context is gone and scripting ended for the page, with an error.
            assert!(page.script.as_ref().unwrap().el.is_none());
            assert!(!v.evaluate_script("console.log(1)"));
            let errors: Vec<_> = v
                .drain_events()
                .into_iter()
                .filter_map(|e| match e {
                    crate::ViewEvent::ScriptError { message } => Some(message),
                    _ => None,
                })
                .collect();
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert!(errors[0].contains("internal engine error"), "{errors:?}");
        });
    }
}
