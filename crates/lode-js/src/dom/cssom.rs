//! CSSOM and CSSOM View basics: `Element.getBoundingClientRect()`, `DOMRect`, `window.getComputedStyle()`
//! and the read-only `CSSStyleDeclaration` it returns.
//!
//! # The page lease
//!
//! Geometry and resolved values need styles and layout that are up to date with the script's own
//! changes, and only the host owns them. The host offers them through the [`LayoutHost`] trait,
//! which sits in a [`LayoutSlot`] (`Rc<RefCell<Option<Box<dyn LayoutHost>>>`) the context holds
//! permanently (`JsContext::attach_layout_slot`). The slot is **empty except while a script runs**:
//! the host fills it for the run and empties it after (a guard with a `Drop`, like the document
//! lease). A query borrows the slot and the document cell, passes the real document to the host
//! (which may swap it into its page, restyle, relayout, and swap it back), and answers. Outside a
//! run the slot is empty and every query throws `InvalidStateError`; the host holding the slot or
//! the document is the same error. A query never calls back into script while it holds a borrow.
//!
//! # What is and is not here
//!
//! - `getBoundingClientRect()`: a `DOMRect` in CSS px relative to the viewport (the host decides
//!   the rules; `lodestone::cssom` documents them); CSS `zoom` scales it as painted.
//! - `Element.currentCSSZoom`: the element's effective zoom (1 when not rendered); the other
//!   geometry metrics (`offset*`, `client*`, `scroll*`) are unscaled by it.
//! - `DOMRectReadOnly` and `DOMRect`: constructible, with `x`, `y`, `width`, `height` (settable
//!   on `DOMRect`), `top`, `right`, `bottom`, `left`, `toJSON()` and `DOMRect.fromRect()`.
//! - `getComputedStyle(element, pseudo?)`: a live, read-only `CSSStyleDeclaration` with
//!   `getPropertyValue`, `getPropertyPriority` (always `""`), `item`, `length`, `cssText` (always
//!   `""`), `parentRule` (`null`), and a getter per serialized property in both spellings
//!   (`style.marginTop`, `style["margin-top"]`, `style.cssFloat`). Every write (`setProperty`,
//!   `removeProperty`, the setters, `cssText`) throws `NoModificationAllowedError`. `length` and
//!   `item(i)` list the properties `lode_css::computed_property_names` serializes (no custom
//!   properties or shorthands). `getPropertyValue("--x")` reads a custom property. Indexed access (`style[0]`)
//!   is not supported. A property the host does not serialize reads as `""` (a known gap, see
//!   `docs/features.toml`).
//! - Pseudo-elements: `::before`, `::after` and `::marker` (also with a single colon for the
//!   first two) read the generated box's style when the page has one, else the declaration is
//!   empty; `::first-line` and `::first-letter` and every other string give an empty declaration
//!   (CSSOM: no such pseudo-element). Also the legacy single-colon `:first-line`/`:first-letter`.
//!
//! Every property value is computed by the host on demand, so a declaration obtained before a
//! change reads the new values afterwards (and forces a layout when it does).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use boa_engine::object::{ConstructorBuilder, FunctionObjectBuilder, builtins::JsArray};
use boa_engine::property::{Attribute, PropertyDescriptor};
use boa_engine::{
    Context, JsData, JsError, JsObject, JsResult, JsString, JsSymbol, JsValue, NativeFunction,
    js_string,
};
use boa_gc::{Finalize, Trace};
use lode_dom::{Document, NodeId};

/// Metrics from a single layout snapshot in CSS pixels (unscaled by the element's
/// effective zoom, except that `zoom` lets the observers restore the scaled client box).
#[derive(Debug)]
pub struct Geometry {
    /// Left border, top border, padding-box width and height, unscaled.
    pub client: [f32; 4],
    /// Current x and y offsets and total scrollable width and height, unscaled.
    pub scroll: [f32; 4],
    /// Position relative to offset_parent and border-box dimensions, unscaled.
    pub offset: [f32; 4],
    pub offset_parent: Option<NodeId>,
    /// Whether this box skips its contents in the current paint projection.
    pub auto_skipped: bool,
    /// Content rect relative to the padding edge, unscaled.
    pub content: [f32; 4],
    pub clips: [bool; 2],
    /// `position: fixed`: no scroll of the viewport moves the box.
    pub fixed: bool,
    /// The element's effective zoom (1 for the viewport and the root's viewport metrics),
    /// for the observers' scaled client boxes.
    pub zoom: f32,
    /// A table element: its `overflow` applies to the table wrapper, not its grid box.
    pub table: bool,
    /// `overflow-x` or `overflow-y` makes this a scroll container (`hidden`, `scroll`, `auto`).
    pub scrolls: bool,
}

/// One side of an `IntersectionObserver` `scrollMargin`, unresolved (CSS px or a percentage of
/// the scrollport size on that axis).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct ScrollMargin {
    pub percent: bool,
    pub value: f64,
}

impl ScrollMargin {
    /// The margin in CSS px for an undilated scrollport `width` and `height`; percentages resolve
    /// against the axis they belong to (IntersectionObserver `apply scroll margin to a scrollport`).
    pub fn resolve(self, reference: f64) -> f64 {
        if self.percent {
            reference * self.value / 100.0
        } else {
            self.value
        }
    }
}

/// The answer of [`LayoutHost::visible_part`], in CSS pixels relative to the viewport.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct VisiblePart {
    /// The border box as `[x, y, width, height]`.
    pub rect: [f64; 4],
    /// The left, top, right and bottom edge that clipping leaves, infinite where nothing clips.
    pub clip: [f64; 4],
    /// Whether the element has a box or text at all.
    pub rendered: bool,
    /// Whether the element is in the containing block chain of the root (true without one).
    pub contained: bool,
}

impl Default for VisiblePart {
    fn default() -> Self {
        VisiblePart {
            rect: [0.0; 4],
            clip: [
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
                f64::INFINITY,
                f64::INFINITY,
            ],
            rendered: false,
            contained: true,
        }
    }
}

impl Default for Geometry {
    fn default() -> Self {
        Geometry {
            client: [0.0; 4],
            scroll: [0.0; 4],
            offset: [0.0; 4],
            offset_parent: None,
            auto_skipped: false,
            content: [0.0; 4],
            clips: [false; 2],
            fixed: false,
            zoom: 1.0,
            table: false,
            scrolls: false,
        }
    }
}

use super::{
    Builder, Native, Shared, arg_string, getter, illegal, method, this_element, type_error,
};

/// The pseudo-element a computed-style query is about.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Pseudo {
    /// The element itself.
    None,
    /// The element itself, and its computed values where script otherwise gets the used ones
    /// (`computedStyleMap()`).
    Computed,
    Before,
    After,
    Marker,
    /// `::placeholder` on a text field or `textarea`.
    Placeholder,
    /// `::details-content` on a `details` element.
    DetailsContent,
    /// `::file-selector-button` on a file input.
    FileSelectorButton,
    /// `::first-line`, `::first-letter`: parsed, but the page does not expose their style.
    FirstLine,
    FirstLetter,
    /// Not a pseudo-element selector this engine knows: the declaration is empty.
    Invalid,
}

impl Pseudo {
    /// Parses the second argument of `getComputedStyle` (case-insensitive; the empty string is
    /// the element).
    fn parse(s: &str) -> Pseudo {
        match s.to_ascii_lowercase().as_str() {
            "" => Pseudo::None,
            "::before" | ":before" | "before" => Pseudo::Before,
            "::after" | ":after" | "after" => Pseudo::After,
            "::marker" => Pseudo::Marker,
            "::placeholder" => Pseudo::Placeholder,
            "::details-content" => Pseudo::DetailsContent,
            "::file-selector-button" => Pseudo::FileSelectorButton,
            "::first-line" | ":first-line" => Pseudo::FirstLine,
            "::first-letter" | ":first-letter" => Pseudo::FirstLetter,
            _ => Pseudo::Invalid,
        }
    }
}

/// The CSS box that `GeometryUtils` measures on a fragment (CSSOM View 1 §11.1).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BoxKind {
    Border,
    Margin,
    Padding,
    Content,
}

/// A pseudo-element that a `CSSPseudoElement` stands for (CSS Pseudo-Elements 4 §7.1).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum PseudoKind {
    Before,
    After,
}

impl PseudoKind {
    /// The normalized pseudo-element selector text.
    pub fn selector(self) -> &'static str {
        match self {
            PseudoKind::Before => "::before",
            PseudoKind::After => "::after",
        }
    }

    /// The cascade's pseudo-element kind.
    pub fn element(self) -> lode_css::PseudoElement {
        match self {
            PseudoKind::Before => lode_css::PseudoElement::Before,
            PseudoKind::After => lode_css::PseudoElement::After,
        }
    }

    /// Parses a pseudo-element selector for `Element.pseudo()` and
    /// `CSSPseudoElement.pseudo()`: only the generated-content pseudo-elements this engine
    /// exposes here (`::before` and `::after`, with the legacy single-colon form and ASCII
    /// case-insensitivity) are supported; `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "::before" | ":before" => Some(PseudoKind::Before),
            "::after" | ":after" => Some(PseudoKind::After),
            _ => None,
        }
    }
}

/// Where the border box of a `GeometryUtils` node is in viewport coordinates, and the box's
/// origin in its border-box local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeTransform {
    /// The 2D affine transform `[a, b, c, d, e, f]` (CSS `matrix()` order) from the node's
    /// border-box local coordinates to its document's viewport.
    pub matrix: [f64; 6],
    /// The top-left corner of the requested CSS box in border-box local coordinates.
    pub origin: [f64; 2],
    /// Whether the node has a box at all (`display: none` has none).
    pub has_box: bool,
}

impl Default for NodeTransform {
    fn default() -> Self {
        Self {
            matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            origin: [0.0, 0.0],
            has_box: false,
        }
    }
}

/// Why a [`LayoutHost`] could not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// Not available now (no layout exists): `InvalidStateError`.
    Unavailable(String),
    /// A cap was hit: `QuotaExceededError`.
    Quota(String),
}

/// What the host offers to script: layout-dependent answers, computed after bringing styles and
/// layout up to date with the document. `doc` is the real document (leased into the context for
/// the run); an implementation that needs it elsewhere swaps it out and back before returning.
pub trait LayoutHost {
    fn css_animations(
        &mut self,
        _: &mut Document,
    ) -> Result<Vec<(NodeId, lode_dom::WebAnimation)>, LayoutError> {
        Ok(Vec::new())
    }
    /// The partial document's applicable inline faces while parsing.
    /// After commit a flush updates the shared registry directly.
    fn font_rules(&mut self, _: &mut Document) -> Result<Vec<lode_css::FontFaceRule>, LayoutError> {
        Ok(Vec::new())
    }
    /// Selected URL, density-corrected intrinsic size and completion state from the image loader.
    fn image_status(
        &mut self,
        _: &mut Document,
        _: NodeId,
    ) -> Result<Option<(String, u32, u32, bool)>, LayoutError> {
        Ok(None)
    }
    /// An image already loaded by the core and its origin-clean flag.
    fn canvas_image(
        &mut self,
        _: &mut Document,
        _: NodeId,
    ) -> Result<Option<(std::sync::Arc<lode_image::DecodedImage>, bool)>, LayoutError> {
        Ok(None)
    }
    /// The text of the external stylesheet of the `<link>` `node`, only when the core holds
    /// an arrived, origin-clean result for it (CORS-same-origin with this document, after
    /// redirects). `None` (pending, failed, cross-origin without CORS, an opaque document)
    /// makes CSSOM reads and mutations of the sheet throw `SecurityError`.
    fn link_sheet_text(
        &mut self,
        _: &mut Document,
        _: NodeId,
    ) -> Result<Option<std::sync::Arc<str>>, LayoutError> {
        Ok(None)
    }
    /// A CSSOM mutation of the `<link>` sheet of `node`: its new text, taken only when
    /// [`LayoutHost::link_sheet_text`] would answer for it now (checked again by the host). The
    /// next rendering update applies it, and `link_sheet_text` gives this allocation. `false`: refused (`SecurityError`).
    fn set_link_sheet_text(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: std::sync::Arc<str>,
    ) -> Result<bool, LayoutError> {
        Ok(false)
    }
    /// The border box of `node` as `[x, y, width, height]` in CSS px relative to the viewport;
    /// all zeros for an element without a box.
    fn bounding_rect(&mut self, doc: &mut Document, node: NodeId) -> Result<[f64; 4], LayoutError>;

    /// Untransformed layout metrics. A missing node denotes the viewport. The scrollable size
    /// takes a walk of all that is in the element, so it is only there when `scrollable` asks
    /// for it.
    fn geometry(
        &mut self,
        _: &mut Document,
        _: Option<NodeId>,
        _scrollable: bool,
    ) -> Result<Geometry, LayoutError> {
        Ok(Geometry::default())
    }

    /// What `IntersectionObserver` asks of a target: where it is, and what the boxes between it
    /// and `root` (all of them without one) leave of it.
    fn visible_part(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        _root: Option<NodeId>,
    ) -> Result<VisiblePart, LayoutError> {
        Ok(VisiblePart {
            rect: self.bounding_rect(doc, node)?,
            rendered: !self.client_rects(doc, node)?.is_empty(),
            ..VisiblePart::default()
        })
    }

    /// Like [`Self::visible_part`], expanding the clip rect of every scroll container between
    /// the target and `root` (and of the root itself) by the observer's `scrollMargin`, given in
    /// top, right, bottom and left order.
    fn visible_part_with_scroll_margin(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        root: Option<NodeId>,
        _scroll_margin: [ScrollMargin; 4],
    ) -> Result<VisiblePart, LayoutError> {
        self.visible_part(doc, node, root)
    }

    /// Element owners in front-to-back paint order, for a viewport point.
    fn hits(&mut self, _: &mut Document, _: f32, _: f32) -> Result<Vec<NodeId>, LayoutError> {
        Ok(vec![])
    }

    fn caret(
        &mut self,
        _: &mut Document,
        _: CaretQuery,
    ) -> Result<Option<(NodeId, usize)>, LayoutError> {
        Ok(None)
    }
    /// Text fragments clipped to a pair of UTF-16 boundary offsets.
    fn text_rects(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: [usize; 2],
    ) -> Result<Vec<[f64; 4]>, LayoutError> {
        Ok(vec![])
    }

    /// The text of `node` as rendered (`innerText`); `None` when it is not rendered or the host
    /// cannot tell.
    fn rendered_text(
        &mut self,
        _: &mut Document,
        _: NodeId,
    ) -> Result<Option<String>, LayoutError> {
        Ok(None)
    }

    /// Which of `nodes` the styles let take the focus: rendered, and with `visibility: visible`.
    fn focus_shown(
        &mut self,
        doc: &mut Document,
        nodes: &[NodeId],
    ) -> Result<Vec<bool>, LayoutError> {
        Ok(not_hidden(doc, nodes))
    }

    /// The CSS border fragments in viewport coordinates.
    fn client_rects(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Vec<[f64; 4]>, LayoutError> {
        Ok(vec![self.bounding_rect(doc, node)?])
    }

    /// Where the border box of a `GeometryUtils` node (an element, text node or document) is,
    /// for a coordinate conversion. `box_kind` selects the box whose top-left corner `origin`
    /// reports in the node's border-box local coordinates.
    fn geometry_transform(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: BoxKind,
    ) -> Result<NodeTransform, LayoutError> {
        Ok(NodeTransform::default())
    }

    /// The box fragments of a `GeometryUtils` node, as four corners each in viewport
    /// coordinates, capped at 16,384 like `getClientRects`.
    fn box_quads(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: BoxKind,
    ) -> Result<Vec<[[f64; 2]; 4]>, LayoutError> {
        Ok(Vec::new())
    }

    /// Where the box of the pseudo-element `pseudo` of `element` is, like
    /// [`Self::geometry_transform`]. `has_box` is false when the pseudo-element generates no
    /// box.
    fn pseudo_geometry_transform(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: PseudoKind,
        _: BoxKind,
    ) -> Result<NodeTransform, LayoutError> {
        Ok(NodeTransform::default())
    }

    /// The box fragments generated by the pseudo-element `pseudo` of `element`, like
    /// [`Self::box_quads`]. Empty when the pseudo-element generates no boxes.
    fn pseudo_box_quads(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: PseudoKind,
        _: BoxKind,
    ) -> Result<Vec<[[f64; 2]; 4]>, LayoutError> {
        Ok(Vec::new())
    }

    /// The bounding box of an element in an inline `<svg>` in its own coordinates: `x`, `y`,
    /// width and height. `None` when it is not rendered.
    fn shape_box(&mut self, _: &mut Document, _: NodeId) -> Result<Option<[f32; 4]>, LayoutError> {
        Ok(None)
    }

    /// The shape `node` of an inline `<svg>` as SVG text with the geometry of its style.
    fn shape_source(&mut self, _: &mut Document, _: NodeId) -> Result<Option<String>, LayoutError> {
        Ok(None)
    }

    /// Scroll the viewport or a scrolling box to an absolute position in CSS pixels; `relative`
    /// is set for `scrollBy`, whose scroll counts as a relative scroll.
    fn scroll_to(
        &mut self,
        _: &mut Document,
        _: Option<NodeId>,
        _: [f32; 2],
        _: Option<bool>,
        _: bool,
    ) -> Result<(), LayoutError> {
        Ok(())
    }

    /// The resolved value of the property `property` (lower case, or a custom property starting
    /// with `--`) of `node` or its pseudo-element: `Ok(None)` when the pseudo-element does not
    /// exist; `Ok(Some(""))` for a property the host does not serialize.
    fn computed_value(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        pseudo: Pseudo,
        property: &str,
    ) -> Result<Option<String>, LayoutError>;

    /// The `@property` registrations of the document's style sheets for `name`, for
    /// `CSS.registerProperty()` duplicate and cap checks. The default registers nothing.
    fn property_registration(
        &mut self,
        _: &mut Document,
        _: &str,
    ) -> Result<lode_css::PropertyRegistrations, LayoutError> {
        Ok(lode_css::PropertyRegistrations::default())
    }
}

/// What [`LayoutHost::focus_shown`] answers without styles: no `hidden` attribute in the way.
pub(super) fn not_hidden(doc: &Document, nodes: &[NodeId]) -> Vec<bool> {
    let hidden = |n: NodeId| doc.element(n).is_some_and(|e| e.attr("hidden").is_some());
    nodes
        .iter()
        .map(|&n| !hidden(n) && !doc.ancestors(n).any(hidden))
        .collect()
}

/// The answers for a document that is never rendered: no element has a box, and a computed
/// style is empty.
struct Unrendered;

impl LayoutHost for Unrendered {
    fn bounding_rect(&mut self, _: &mut Document, _: NodeId) -> Result<[f64; 4], LayoutError> {
        Ok([0.0; 4])
    }
    fn client_rects(&mut self, _: &mut Document, _: NodeId) -> Result<Vec<[f64; 4]>, LayoutError> {
        Ok(Vec::new())
    }
    fn computed_value(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: Pseudo,
        _: &str,
    ) -> Result<Option<String>, LayoutError> {
        Ok(Some(String::new()))
    }
}

/// The slot of a document that is never rendered.
pub(super) fn unrendered() -> LayoutSlot {
    let host: Box<dyn LayoutHost> = Box::new(Unrendered);
    Rc::new(RefCell::new(Some(host)))
}

/// The page lease: holds the host while a script runs, `None` otherwise.
pub type LayoutSlot = Rc<RefCell<Option<Box<dyn LayoutHost>>>>;

/// Runs `f` with the host and the real document, or throws.
pub(super) fn query<R>(
    shared: &Rc<Shared>,
    f: impl FnOnce(&mut dyn LayoutHost, &mut Document) -> Result<R, LayoutError>,
) -> JsResult<R> {
    let slot = shared
        .layout
        .borrow()
        .clone()
        .ok_or_else(|| unavailable(shared))?;
    let mut guard = slot.try_borrow_mut().map_err(|_| shared.busy())?;
    let host = guard.as_mut().ok_or_else(|| unavailable(shared))?;
    let mut doc = shared.doc_mut()?;
    f(&mut **host, &mut doc).map_err(|e| match e {
        LayoutError::Unavailable(m) => shared.exc("InvalidStateError", m),
        LayoutError::Quota(m) => shared.exc("QuotaExceededError", m),
    })
}

/// Runs `f` with the host and the real document when a host is in the slot and not busy;
/// `None` when no host is attached (a document without styles or layout).
pub(super) fn try_query<R>(
    shared: &Rc<Shared>,
    f: impl FnOnce(&mut dyn LayoutHost, &mut Document) -> Result<R, LayoutError>,
) -> JsResult<Option<R>> {
    let Some(slot) = shared.layout.borrow().clone() else {
        return Ok(None);
    };
    let mut guard = slot.try_borrow_mut().map_err(|_| shared.busy())?;
    let Some(host) = guard.as_mut() else {
        return Ok(None);
    };
    let mut doc = shared.doc_mut()?;
    f(&mut **host, &mut doc).map(Some).map_err(|e| match e {
        LayoutError::Unavailable(m) => shared.exc("InvalidStateError", m),
        LayoutError::Quota(m) => shared.exc("QuotaExceededError", m),
    })
}

fn unavailable(shared: &Shared) -> JsError {
    shared.exc(
        "InvalidStateError",
        "layout information is only available while a script runs",
    )
}

// ---- DOMRect ----

/// The native data of a `DOMRect` / `DOMRectReadOnly`: `x`, `y`, `width`, `height`.
#[derive(Trace, JsData)]
pub(super) struct RectData {
    #[unsafe_ignore_trace]
    v: Cell<[f64; 4]>,
}

impl Finalize for RectData {}

fn this_rect<R>(this: &JsValue, f: impl FnOnce(&RectData) -> R) -> JsResult<R> {
    let obj = this.as_object().ok_or_else(illegal)?;
    let d = obj.downcast_ref::<RectData>().ok_or_else(illegal)?;
    Ok(f(&d))
}

/// A new `DOMRect` with prototype `proto`.
pub(super) fn new_rect(proto: &JsObject, v: [f64; 4]) -> JsValue {
    JsObject::from_proto_and_data(proto.clone(), RectData { v: Cell::new(v) }).into()
}

fn rect_get(this: &JsValue, i: usize) -> JsResult<JsValue> {
    this_rect(this, |r| JsValue::from(r.v.get()[i]))
}

fn rect_set(this: &JsValue, args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<JsValue> {
    let n = args.first().cloned().unwrap_or_default().to_number(ctx)?;
    this_rect(this, |r| {
        let mut v = r.v.get();
        v[i] = n;
        r.v.set(v);
    })?;
    Ok(JsValue::undefined())
}

/// `[top, right, bottom, left]` of `[x, y, w, h]` (CSSOM View: min and max of both edges).
fn edges(v: [f64; 4]) -> [f64; 4] {
    let [x, y, w, h] = v;
    [y.min(y + h), x.max(x + w), y.max(y + h), x.min(x + w)]
}

fn rect_edge(this: &JsValue, i: usize) -> JsResult<JsValue> {
    this_rect(this, |r| JsValue::from(edges(r.v.get())[i]))
}

/// `new DOMRect(x = 0, y = 0, width = 0, height = 0)`; `this` is the new target.
fn rect_construct(new_target: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(target) = new_target.as_object() else {
        return Err(type_error(
            "Failed to construct 'DOMRect': Please use the 'new' operator",
        ));
    };
    let proto = target
        .get(js_string!("prototype"), ctx)?
        .as_object()
        .ok_or_else(|| type_error("DOMRect: bad prototype"))?;
    let mut v = [0.0; 4];
    for (i, slot) in v.iter_mut().enumerate() {
        if let Some(a) = args.get(i).filter(|a| !a.is_undefined()) {
            *slot = a.to_number(ctx)?;
        }
    }
    Ok(new_rect(&proto, v))
}

/// `DOMRect.fromRect(other = {})`: the four members of a dictionary.
fn rect_from_rect(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let proto = this
        .as_object()
        .ok_or_else(illegal)?
        .get(js_string!("prototype"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let mut v = [0.0; 4];
    if let Some(o) = args.first().filter(|a| !a.is_null_or_undefined()) {
        let o = o.to_object(ctx)?;
        for (slot, name) in v.iter_mut().zip(["x", "y", "width", "height"]) {
            let p = o.get(JsString::from(name), ctx)?;
            if !p.is_undefined() {
                *slot = p.to_number(ctx)?;
            }
        }
    }
    Ok(new_rect(&proto, v))
}

fn rect_to_json(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let v = this_rect(this, |r| r.v.get())?;
    let e = edges(v);
    let o = JsObject::with_object_proto(ctx.intrinsics());
    for (name, value) in [
        ("x", v[0]),
        ("y", v[1]),
        ("width", v[2]),
        ("height", v[3]),
        ("top", e[0]),
        ("right", e[1]),
        ("bottom", e[2]),
        ("left", e[3]),
    ] {
        o.create_data_property_or_throw(JsString::from(name), value, ctx)?;
    }
    Ok(o.into())
}

fn rect_members(b: &mut Builder<'_>) {
    getter(b, "x", |t, _, _| rect_get(t, 0));
    getter(b, "y", |t, _, _| rect_get(t, 1));
    getter(b, "width", |t, _, _| rect_get(t, 2));
    getter(b, "height", |t, _, _| rect_get(t, 3));
    getter(b, "top", |t, _, _| rect_edge(t, 0));
    getter(b, "right", |t, _, _| rect_edge(t, 1));
    getter(b, "bottom", |t, _, _| rect_edge(t, 2));
    getter(b, "left", |t, _, _| rect_edge(t, 3));
    method(b, "toJSON", 0, rect_to_json);
}

/// What the interfaces of this module add to [`super::Protos`].
pub(super) struct CssomProtos {
    pub dom_rect: JsObject,
    pub style_decl: JsObject,
}

/// Defines `DOMRectReadOnly`, `DOMRect`, `CSSStyleDeclaration` and the global `getComputedStyle`.
pub(super) fn install(ctx: &mut Context) -> JsResult<CssomProtos> {
    // DOMRectReadOnly
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(rect_construct));
    b.name("DOMRectReadOnly").length(0);
    rect_members(&mut b);
    super::shown_static(
        &mut b,
        NativeFunction::from_fn_ptr(rect_from_rect),
        "fromRect",
        0,
    );
    let ro = b.build();
    let (ro_ctor, ro_proto): (JsObject, JsObject) = (ro.constructor(), ro.prototype());
    ctx.register_global_property(
        js_string!("DOMRectReadOnly"),
        ro_ctor.clone(),
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )?;
    // DOMRect: the four members are writable.
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(rect_construct));
    b.name("DOMRect")
        .length(0)
        .inherit(ro_proto)
        .custom_prototype(ro_ctor);
    super::accessor(
        &mut b,
        "x",
        |t, _, _| rect_get(t, 0),
        |t, a, c| rect_set(t, a, 0, c),
    );
    super::accessor(
        &mut b,
        "y",
        |t, _, _| rect_get(t, 1),
        |t, a, c| rect_set(t, a, 1, c),
    );
    super::accessor(
        &mut b,
        "width",
        |t, _, _| rect_get(t, 2),
        |t, a, c| rect_set(t, a, 2, c),
    );
    super::accessor(
        &mut b,
        "height",
        |t, _, _| rect_get(t, 3),
        |t, a, c| rect_set(t, a, 3, c),
    );
    let dr = b.build();
    let dom_rect = dr.prototype();
    ctx.register_global_property(
        js_string!("DOMRect"),
        dr.constructor(),
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )?;

    // CSSStyleDeclaration
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(illegal_constructor));
    b.name("CSSStyleDeclaration").length(0);
    style_members(&mut b);
    let sd = b.build();
    let style_decl = sd.prototype();
    ctx.register_global_property(
        js_string!("CSSStyleDeclaration"),
        sd.constructor(),
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )?;
    ctx.register_global_callable(
        js_string!("getComputedStyle"),
        1,
        NativeFunction::from_fn_ptr(get_computed_style),
    )?;
    Ok(CssomProtos {
        dom_rect,
        style_decl,
    })
}

fn illegal_constructor(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Err(type_error("Illegal constructor"))
}

// ---- Element.getBoundingClientRect ----

fn get_bounding_client_rect(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(this)?;
    let r = query(&shared, |host, doc| {
        if doc.element(id).is_none() {
            return Err(LayoutError::Unavailable("the node no longer exists".into()));
        }
        host.bounding_rect(doc, id)
    })?;
    Ok(new_rect(&shared.protos.dom_rect, r))
}

/// `Element.prototype.getBoundingClientRect`.
pub(super) fn element_members(b: &mut Builder<'_>) {
    method(b, "getBoundingClientRect", 0, get_bounding_client_rect);
}

// ---- CSSStyleDeclaration ----

/// The native data of a computed-style declaration. Pins its node, like a collection.
#[derive(Trace, JsData)]
struct StyleDecl {
    #[unsafe_ignore_trace]
    id: NodeId,
    #[unsafe_ignore_trace]
    shared: Rc<Shared>,
    #[unsafe_ignore_trace]
    pseudo: Pseudo,
}

impl Finalize for StyleDecl {
    fn finalize(&self) {
        self.shared.release_later(&[self.id]);
    }
}

fn this_decl(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>, Pseudo)> {
    let obj = this.as_object().ok_or_else(illegal)?;
    let d = obj.downcast_ref::<StyleDecl>().ok_or_else(illegal)?;
    Ok((d.id, d.shared.clone(), d.pseudo))
}

fn get_computed_style(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let undefined = JsValue::undefined();
    let (id, shared) = this_element(args.first().unwrap_or(&undefined)).map_err(|e| {
        // A stale element keeps its own error; anything else is the WebIDL type error.
        if super::describe_exception(&e).is_some() {
            e
        } else {
            type_error(
                "Failed to execute 'getComputedStyle' on 'Window': parameter 1 is not of type 'Element'.",
            )
        }
    })?;
    let pseudo = match args.get(1) {
        None => Pseudo::None,
        Some(v) if v.is_null_or_undefined() => Pseudo::None,
        Some(_) => Pseudo::parse(&arg_string(args, 1, ctx)?),
    };
    {
        // The declaration pins the node until it is collected.
        let mut doc = shared.doc_mut()?;
        if doc.get(id).is_none() {
            return Err(shared.stale());
        }
        doc.pin(id);
    }
    let proto = indexed_proto(&shared, ctx)?;
    Ok(JsObject::from_proto_and_data(proto, StyleDecl { id, shared, pseudo }).into())
}

/// The prototype of the computed styles, between them and `CSSStyleDeclaration.prototype`.
struct IndexedProto(JsObject);

/// The names by index, `style[0]`, are the same for every element: they are properties of one
/// object that the declarations inherit from, made when a page first asks for a style. A proxy
/// for each declaration would make every other read slower.
fn indexed_proto(shared: &Shared, ctx: &mut Context) -> JsResult<JsObject> {
    if let Some(proto) = ctx.get_data::<IndexedProto>() {
        return Ok(proto.0.clone());
    }
    let proto = JsObject::with_null_proto();
    proto.set_prototype_of(Some(shared.protos.style_decl.clone()), ctx)?;
    for (i, name) in ordered_names().enumerate() {
        let name = PropertyDescriptor::builder()
            .value(JsString::from(name))
            .writable(false)
            .enumerable(true)
            .configurable(true);
        proto.define_property_or_throw(i as u32, name, ctx)?;
    }
    ctx.insert_data(IndexedProto(proto.clone()));
    Ok(proto)
}

/// The properties of a computed style in the order of their indexes. Serialization uses a
/// lexically sorted table for binary search. CSSOM enumerates standard names first, then the
/// vendor-prefixed group.
fn ordered_names() -> impl Iterator<Item = &'static str> {
    let properties = lode_css::COMPUTED_PROPERTIES;
    let (prefixed, standard) =
        properties.split_at(properties.partition_point(|(name, _)| name.starts_with('-')));
    standard.iter().chain(prefixed).map(|(name, _)| *name)
}

fn no_modification() -> impl Fn(&Rc<Shared>) -> JsError {
    |s| {
        s.exc(
            "NoModificationAllowedError",
            "the computed style declaration is read-only",
        )
    }
}

/// The value of `property`; `None` when the declaration has no values: its pseudo-element does
/// not exist (or is not one this engine knows). `Some("")` is a property the host does not
/// serialize.
fn read_property(
    id: NodeId,
    shared: &Rc<Shared>,
    pseudo: Pseudo,
    property: &str,
) -> JsResult<Option<String>> {
    if pseudo == Pseudo::Invalid {
        return Ok(None);
    }
    query(shared, |host, doc| {
        if doc.get(id).is_none() {
            return Err(LayoutError::Unavailable("the node no longer exists".into()));
        }
        host.computed_value(doc, id, pseudo, property)
    })
}

/// The computed value of `property` of the element `element`; empty when it has none.
pub(super) fn computed_text(element: &JsValue, property: &str) -> JsResult<String> {
    let (id, shared) = this_element(element)?;
    let name = lode_css::standard_name(property);
    Ok(read_property(id, &shared, Pseudo::Computed, name)?.unwrap_or_default())
}

fn js_str(s: &str) -> JsValue {
    JsString::from(s).into()
}

fn get_property_value(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared, pseudo) = this_decl(this)?;
    let name = super::arg_string_required(args, 0, ctx, "getPropertyValue")?;
    // Property names are ASCII case-insensitive, custom property names are not.
    let name = if name.starts_with("--") {
        name
    } else {
        lode_css::standard_name(&name.to_ascii_lowercase()).to_owned()
    };
    Ok(js_str(
        &read_property(id, &shared, pseudo, &name)?.unwrap_or_default(),
    ))
}

/// Whether the declaration has any properties: its element or pseudo-element has a style.
fn exists(id: NodeId, shared: &Rc<Shared>, pseudo: Pseudo) -> JsResult<bool> {
    Ok(read_property(id, shared, pseudo, "display")?.is_some())
}

fn length(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared, pseudo) = this_decl(this)?;
    if !exists(id, &shared, pseudo)? {
        return Ok(JsValue::from(0));
    }
    Ok(JsValue::from(
        lode_css::computed_property_names().count() as u32
    ))
}

/// `[Symbol.iterator]`: the names of the properties.
fn names(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let n = length(this, &[], ctx)?.to_u32(ctx)?;
    let names = (0..n)
        .map(|i| item(this, &[i.into()], ctx))
        .collect::<JsResult<Vec<_>>>()?;
    let list = JsArray::from_iter(names, ctx);
    let values = list.get(JsSymbol::iterator(), ctx)?;
    let values = values.as_callable().ok_or_else(illegal)?;
    values.call(&list.into(), &[], ctx)
}

fn item(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared, pseudo) = this_decl(this)?;
    let Some(arg) = args.first() else {
        return Err(type_error(
            "Failed to execute 'item' on 'CSSStyleDeclaration': 1 argument required, but only 0 present.",
        ));
    };
    let i = arg.to_u32(ctx)?;
    if !exists(id, &shared, pseudo)? {
        return Ok(js_str(""));
    }
    Ok(js_str(ordered_names().nth(i as usize).unwrap_or("")))
}

fn set_property(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, shared, _) = this_decl(this)?;
    Err(no_modification()(&shared))
}

fn css_text_get(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    this_decl(this)?;
    Ok(js_str(""))
}

/// A getter for the property `name`, as a function the accessor owns.
fn property_getter(name: &'static str) -> NativeFunction {
    NativeFunction::from_copy_closure(move |this, _, _| {
        let (id, shared, pseudo) = this_decl(this)?;
        Ok(js_str(
            &read_property(id, &shared, pseudo, name)?.unwrap_or_default(),
        ))
    })
}

fn style_members(b: &mut Builder<'_>) {
    method(b, "getPropertyValue", 1, get_property_value);
    method(b, "getPropertyPriority", 1, |this, _, _| {
        this_decl(this)?;
        Ok(js_str(""))
    });
    method(b, "item", 1, item);
    method(b, "setProperty", 2, set_property);
    method(b, "removeProperty", 1, set_property);
    getter(b, "length", length);
    getter(b, "parentRule", |this, _, _| {
        this_decl(this)?;
        Ok(JsValue::null())
    });
    super::accessor(b, "cssText", css_text_get, set_property);
    let names = NativeFunction::from_fn_ptr(names);
    let names = FunctionObjectBuilder::new(b.context().realm(), names)
        .name(js_string!("values"))
        .length(0)
        .build();
    let hidden = Attribute::WRITABLE | Attribute::CONFIGURABLE;
    b.property(JsSymbol::iterator(), names, hidden);
    let realm = b.context().realm().clone();
    let setter: Native = set_property;
    let prefixed: Vec<_> = lode_css::prefixed_names().collect();
    for name in lode_css::computed_property_names().chain(lode_css::computed_shorthand_names()) {
        let get = property_getter(name).to_js_function(&realm);
        let set = NativeFunction::from_fn_ptr(setter).to_js_function(&realm);
        let attr = Attribute::CONFIGURABLE | Attribute::ENUMERABLE;
        b.accessor(
            JsString::from(name),
            Some(get.clone()),
            Some(set.clone()),
            attr,
        );
        let camel = lode_css::camel_case(name);
        let mut also = |key: &str| {
            b.accessor(
                JsString::from(key),
                Some(get.clone()),
                Some(set.clone()),
                attr,
            );
        };
        // `-webkit-x` is `WebkitX` and `webkitX`.
        if let Some(rest) = camel.strip_prefix('W').filter(|_| name.starts_with('-')) {
            also(&format!("w{rest}"));
        }
        if camel != name {
            also(&camel);
        }
        for (old, _) in prefixed.iter().filter(|(_, new)| *new == name) {
            let camel = lode_css::camel_case(old);
            also(old);
            also(&camel);
            also(&format!("w{}", &camel[1..]));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaretUnit {
    Character,
    Word,
    Line,
    LineBoundary,
}
#[derive(Debug, Clone, Copy)]
pub enum CaretQuery {
    Point(f32, f32),
    Move(NodeId, usize, bool, CaretUnit),
}
