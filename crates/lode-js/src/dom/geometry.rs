//! CSSOM View bindings. Only primitive numbers cross the lease, and all
//! Web IDL coercions happen before taking the document borrow.
use super::{
    cssom::{BoxKind, new_rect, query},
    events, illegal,
    lazy::{self, Lazy},
    this_element, wrap_opt,
};
use boa_engine::{Context, JsObject, JsResult, JsValue, object::builtins::JsArray};

/// The numbers of `Geometry` in the order `geometry.js` names them, or only the one with the
/// index of the second argument. The scrollable size is left out of a full list (it is zero).
pub(super) fn metrics(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args.first().ok_or_else(illegal)?;
    let (node, shared) = if target.is_null() {
        (None, events::shared_of(ctx)?)
    } else {
        let (id, shared) = this_element(target)?;
        (Some(id), shared)
    };
    let only = args
        .get(1)
        .and_then(JsValue::as_number)
        .map(|index| index as usize);
    let g = query(&shared, |host, doc| {
        host.geometry(doc, node, matches!(only, Some(6 | 7)))
    })?;
    let numbers = g
        .client
        .into_iter()
        .chain(g.scroll)
        .chain(g.offset)
        .chain(g.content);
    if let Some(index) = only {
        let n = numbers.into_iter().nth(index).ok_or_else(illegal)?;
        return Ok(f64::from(n).into());
    }
    let parent = wrap_opt(&shared, g.offset_parent)?;
    let values = numbers.map(|n| JsValue::from(f64::from(n))).chain([
        parent,
        g.clips[0].into(),
        g.clips[1].into(),
        g.auto_skipped.into(),
        f64::from(g.zoom).into(),
        g.fixed.into(),
        g.table.into(),
        g.scrolls.into(),
    ]);
    Ok(JsArray::from_iter(values, ctx).into())
}

/// Where a target of an `IntersectionObserver` is, the edges that clipping leaves of it below
/// the root (the second argument, `null` for the document), whether it is rendered and whether
/// it is in the root's containing block chain. Arguments 2..10 are the four scroll margins as
/// `(value, isPercentage)` pairs in top, right, bottom, left order.
fn visible(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let root = match args.get(1).filter(|root| !root.is_null()) {
        Some(root) => Some(this_element(root)?.0),
        None => None,
    };
    let mut margin = [crate::ScrollMargin::default(); 4];
    for (i, m) in margin.iter_mut().enumerate() {
        m.value = args
            .get(2 + i * 2)
            .and_then(JsValue::as_number)
            .unwrap_or(0.0);
        m.percent = args
            .get(3 + i * 2)
            .and_then(JsValue::as_boolean)
            .unwrap_or(false);
    }
    let part = query(&shared, |host, doc| {
        host.visible_part_with_scroll_margin(doc, id, root, margin)
    })?;
    let values = part
        .rect
        .into_iter()
        .chain(part.clip)
        .map(JsValue::from)
        .chain([part.rendered.into(), part.contained.into()]);
    Ok(JsArray::from_iter(values, ctx).into())
}

pub(super) fn fragments(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let rects = query(&shared, |host, doc| host.client_rects(doc, id))?;
    Ok(JsArray::from_iter(
        rects
            .into_iter()
            .map(|r| new_rect(&shared.protos.dom_rect, r)),
        ctx,
    )
    .into())
}

fn box_kind(args: &[JsValue], i: usize) -> JsResult<BoxKind> {
    match args.get(i).and_then(JsValue::as_number) {
        Some(0.0) => Ok(BoxKind::Border),
        Some(1.0) => Ok(BoxKind::Margin),
        Some(2.0) => Ok(BoxKind::Padding),
        Some(3.0) => Ok(BoxKind::Content),
        _ => Err(illegal()),
    }
}

/// `GeometryUtils` coordinate conversion data for an element, text node, document or
/// `CSSPseudoElement`: `[a, b, c, d, e, f, originX, originY, hasBox]`.
fn node_transform(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let value = args.first().ok_or_else(illegal)?;
    let kind = box_kind(args, 1)?;
    let t = if let Some((element, pseudo, shared)) = super::pseudo::pseudo_of(value) {
        query(&shared, |host, doc| {
            host.pseudo_geometry_transform(doc, element, pseudo, kind)
        })?
    } else {
        let (id, shared) = super::this_wrapper(value)?;
        query(&shared, |host, doc| host.geometry_transform(doc, id, kind))?
    };
    let values = t
        .matrix
        .into_iter()
        .chain(t.origin)
        .map(JsValue::from)
        .chain([t.has_box.into()]);
    Ok(JsArray::from_iter(values, ctx).into())
}

/// The box quads of a node as a flat list of viewport coordinates, 8 per quad (p1..p4).
fn box_quads(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let value = args.first().ok_or_else(illegal)?;
    let kind = box_kind(args, 1)?;
    let quads = if let Some((element, pseudo, shared)) = super::pseudo::pseudo_of(value) {
        query(&shared, |host, doc| {
            host.pseudo_box_quads(doc, element, pseudo, kind)
        })?
    } else {
        let (id, shared) = super::this_wrapper(value)?;
        query(&shared, |host, doc| host.box_quads(doc, id, kind))?
    };
    let mut values = Vec::with_capacity(quads.len() * 8);
    for quad in quads {
        for point in quad {
            values.push(JsValue::from(point[0]));
            values.push(JsValue::from(point[1]));
        }
    }
    Ok(JsArray::from_iter(values, ctx).into())
}

/// The originating element of the `CSSPseudoElement` `args[0]`, or `null` when it is not one.
fn pseudo_element(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let Some(value) = args.first() else {
        return Ok(JsValue::null());
    };
    let Some((element, _, shared)) = super::pseudo::pseudo_of(value) else {
        return Ok(JsValue::null());
    };
    super::wrap(&shared, element)
}

/// The parent document and its `iframe` element for a frame document of this agent; `null` for
/// a top-level document or one whose container is not reachable.
fn container(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = super::this_wrapper(args.first().ok_or_else(illegal)?)?;
    let is_document = super::read(&shared, id, |d| {
        matches!(d.data(id), lode_dom::NodeData::Document)
    })?;
    if !is_document {
        return Err(super::type_error("Expected a Document"));
    }
    let Some((parent, iframe)) = super::windows::container_of(&shared, ctx) else {
        return Ok(JsValue::null());
    };
    let root = parent.doc()?.root();
    let doc = super::wrap(&parent, root)?;
    let element = super::wrap(&parent, iframe)?;
    Ok(JsArray::from_iter([doc, element], ctx).into())
}

fn scroll(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args.first().ok_or_else(illegal)?;
    let (node, shared) = if target.is_null() {
        (None, events::shared_of(ctx)?)
    } else {
        let (id, shared) = this_element(target)?;
        (Some(id), shared)
    };
    let coord = |i: usize| {
        args.get(i)
            .and_then(JsValue::as_number)
            .filter(|n| n.is_finite())
            .unwrap_or_default()
            .clamp(-1e30, 1e30) as f32
    };
    query(&shared, |host, doc| {
        let behavior = match args
            .get(3)
            .and_then(JsValue::as_string)
            .map(|s| s.to_std_string_lossy())
            .as_deref()
        {
            Some("smooth") => Some(true),
            Some("instant") => Some(false),
            _ => None,
        };
        let relative = args.get(4).and_then(JsValue::as_boolean).unwrap_or(false);
        host.scroll_to(doc, node, [coord(1), coord(2)], behavior, relative)
    })?;
    Ok(JsValue::undefined())
}

#[derive(Default)]
struct Delivery {
    active: std::cell::Cell<bool>,
    ready: std::cell::Cell<bool>,
    /// The observers look also where nothing moved: a target is new, or they are not done.
    fresh: std::cell::Cell<bool>,
}

fn gate(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let d = ctx.get_data::<Delivery>().ok_or_else(illegal)?;
    if let Some(active) = args.first().and_then(JsValue::as_boolean) {
        d.active.set(active);
        d.fresh.set(true);
        return Ok(JsValue::undefined());
    }
    Ok(d.ready.replace(false).into())
}

fn validate(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    this_element(args.first().ok_or_else(illegal)?)?;
    Ok(JsValue::undefined())
}

impl crate::JsCtx<'_> {
    /// Whether a layout update has any observer targets to sample. `moved` is whether anything can
    /// be elsewhere, or have another size, than at the last [`JsContext::deliver_layout`].
    pub fn observes_layout(&self, moved: bool) -> bool {
        self.pending_images()
            || self.pending_fonts()
            || self
                .ctx
                .get_data::<Delivery>()
                .is_some_and(|d| d.active.get() && (moved || d.fresh.get()))
    }

    /// The one-shot gate only opens after layout. The usual eval deadline
    /// and microtask checkpoint cover all samples and callbacks together.
    pub fn deliver_layout(&mut self) -> Result<bool, crate::JsError> {
        let images = self.deliver_images()?;
        let fonts = self.deliver_fonts()? || images;
        if let Some(d) = self.ctx.get_data::<Delivery>().filter(|d| d.active.get()) {
            d.ready.set(true);
            d.fresh.set(false);
            let result = self.eval("__lodeLayoutObservers()");
            if let Some(d) = self.ctx.get_data::<Delivery>() {
                d.ready.set(false);
                let done = matches!(result, Ok(crate::Value::Bool(false)));
                d.fresh.set(d.fresh.get() || !done);
            }
            result.map(|v| fonts || matches!(v, crate::Value::Bool(true)))
        } else {
            Ok(fonts)
        }
    }
}

pub(super) struct Visual(pub JsObject);

// The JS getter registers the original target once, before handing it to
// script. Later host events keep using it if the public property changes.
fn observe(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let visual = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    ctx.insert_data(Visual(visual));
    Ok(JsValue::undefined())
}

pub(super) static VIEW: lazy::Binding = lazy::Binding {
    source: include_str!("geometry.js"),
    hooks: &[
        metrics,
        fragments,
        scroll,
        super::media::size,
        observe,
        node_transform,
        box_quads,
        container,
        pseudo_element,
    ],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &Lazy,
    element: &JsObject,
    pseudo: &JsObject,
) -> JsResult<JsObject> {
    ctx.insert_data(Delivery::default());
    let global = ctx.global_object();
    let html = super::prototype(ctx, "HTMLElement")?;
    let text = super::prototype(ctx, "Text")?;
    let document_proto = super::prototype(ctx, "Document")?;
    let captured = lazy::capture(ctx, include_str!("geometry_capture.js"))?;
    let method = lazy::METHOD | lazy::ENUMERABLE;
    let read = lazy::READ_ONLY | lazy::ENUMERABLE;
    // Scroll methods are data properties: forms and navigation bind them
    // before page code. The stand-ins remain callable after replacement.
    let view = lazy.defer_with(
        ctx,
        &VIEW,
        &[
            (element, "clientLeft", read),
            (element, "clientTop", read),
            (element, "clientWidth", read),
            (element, "clientHeight", read),
            (element, "scrollLeft", lazy::ENUMERABLE),
            (element, "scrollTop", lazy::ENUMERABLE),
            (element, "scrollWidth", read),
            (element, "scrollHeight", read),
            (&html, "offsetLeft", read),
            (&html, "offsetTop", read),
            (&html, "offsetWidth", read),
            (&html, "offsetHeight", read),
            (&html, "offsetParent", read),
            (element, "currentCSSZoom", read),
            (element, "checkVisibility", method),
            (&global, "scrollX", lazy::REPLACEABLE),
            (&global, "scrollY", lazy::REPLACEABLE),
            (&global, "pageXOffset", lazy::REPLACEABLE),
            (&global, "pageYOffset", lazy::REPLACEABLE),
            (&global, "VisualViewport", lazy::HIDDEN),
            (&global, "visualViewport", lazy::REPLACEABLE),
            (&global, "DOMRectList", lazy::HIDDEN),
            (element, "getClientRects", method),
            (&text, "getBoxQuads", method),
            (&text, "convertQuadFromNode", method),
            (&text, "convertRectFromNode", method),
            (&text, "convertPointFromNode", method),
            (&document_proto, "getBoxQuads", method),
            (&document_proto, "convertQuadFromNode", method),
            (&document_proto, "convertRectFromNode", method),
            (&document_proto, "convertPointFromNode", method),
            (element, "scroll", method),
            (element, "scrollTo", method),
            (element, "scrollBy", method),
            (&global, "scroll", method),
            (&global, "scrollTo", method),
            (&global, "scrollBy", method),
            (element, "scrollIntoView", method),
            (element, "scrollIntoViewIfNeeded", method),
            // `geometryMembers` defines these on `Element.prototype` last in `geometry.js`;
            // the placeholders keep the same order as the eager install.
            (element, "getBoxQuads", method),
            (element, "convertQuadFromNode", method),
            (element, "convertRectFromNode", method),
            (element, "convertPointFromNode", method),
            (pseudo, "getBoxQuads", method),
            (pseudo, "convertQuadFromNode", method),
            (pseudo, "convertRectFromNode", method),
            (pseudo, "convertPointFromNode", method),
        ],
        Some(captured),
    )?;
    // What the layout observers read at install beyond the record, read here, where they used
    // to be installed (before any page script).
    let captured = lazy::capture(ctx, LAYOUT_CAPTURE)?;
    let ensure = lazy.defer_with(
        ctx,
        &LAYOUT_OBSERVERS,
        &[
            (&global, "ResizeObserver", lazy::HIDDEN),
            (&global, "IntersectionObserver", lazy::HIDDEN),
            (&global, "IntersectionObserverEntry", lazy::HIDDEN),
            (&global, "ResizeObserverEntry", lazy::HIDDEN),
            (&global, "ResizeObserverSize", lazy::HIDDEN),
        ],
        Some(captured),
    )?;
    lazy::delivery(ctx, "__lodeLayoutObservers", ensure)?;
    Ok(view)
}

/// `ResizeObserver` and `IntersectionObserver`, installed lazily (see `lazy.rs`): nothing reads
/// them at install, and Rust calls into them (`__lodeLayoutObservers`) only once an observer
/// observes a target ([`Delivery`]), or when the page calls that function itself.
pub(super) static LAYOUT_OBSERVERS: lazy::Binding = lazy::Binding {
    source: include_str!("layout_observers.js"),
    hooks: &[metrics, validate, gate, visible],
};

/// The built-ins `layout_observers.js` reads while it installs.
const LAYOUT_CAPTURE: &str = include_str!("observer_capture.js");
