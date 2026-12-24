//! CSSOM View bindings. Only primitive numbers cross the lease, and all
//! Web IDL coercions happen before taking the document borrow.
use super::{
    cssom::{new_rect, query},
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
    ]);
    Ok(JsArray::from_iter(values, ctx).into())
}

/// Where a target of an `IntersectionObserver` is, the edges that clipping leaves of it below
/// the root (the second argument, `null` for the document) and whether it is rendered.
fn visible(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let root = match args.get(1).filter(|root| !root.is_null()) {
        Some(root) => Some(this_element(root)?.0),
        None => None,
    };
    let part = query(&shared, |host, doc| host.visible_part(doc, id, root))?;
    let values = part
        .rect
        .into_iter()
        .chain(part.clip)
        .map(JsValue::from)
        .chain([part.rendered.into()]);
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
        host.scroll_to(doc, node, [coord(1), coord(2)], behavior)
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

impl crate::JsContext {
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
    hooks: &[metrics, fragments, scroll, super::media::size, observe],
};

pub(super) fn install(ctx: &mut Context, lazy: &Lazy, element: &JsObject) -> JsResult<()> {
    ctx.insert_data(Delivery::default());
    let global = ctx.global_object();
    let captured = lazy::capture(
        ctx,
        r#"(function(){
        const bind=f=>Function.call.bind(f);
        const getter=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
        return Object.freeze({__proto__:null, Number, rect:bind(Element.prototype.getBoundingClientRect),
            rectData:bind(DOMRectReadOnly.prototype.toJSON),
            parent:getter(Node.prototype,"parentElement"),root:getter(Document.prototype,"documentElement"),
            mode:getter(Document.prototype,"compatMode")
        });
    })()"#,
    )?;
    let method = lazy::METHOD | lazy::ENUMERABLE;
    let read = lazy::READ_ONLY | lazy::ENUMERABLE;
    // Scroll methods are data properties: forms and navigation bind them
    // before page code. The stand-ins remain callable after replacement.
    lazy.defer_with(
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
            (element, "offsetLeft", read),
            (element, "offsetTop", read),
            (element, "offsetWidth", read),
            (element, "offsetHeight", read),
            (element, "offsetParent", read),
            (element, "currentCSSZoom", read),
            (element, "checkVisibility", method),
            (&global, "scrollX", read),
            (&global, "scrollY", read),
            (&global, "pageXOffset", read),
            (&global, "pageYOffset", read),
            (&global, "VisualViewport", lazy::HIDDEN),
            (&global, "visualViewport", lazy::READ_ONLY),
            (element, "getClientRects", method),
            (element, "scroll", method),
            (element, "scrollTo", method),
            (element, "scrollBy", method),
            (&global, "scroll", method),
            (&global, "scrollTo", method),
            (&global, "scrollBy", method),
            (element, "scrollIntoView", method),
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
    lazy::delivery(ctx, "__lodeLayoutObservers", ensure)
}

/// `ResizeObserver` and `IntersectionObserver`, installed lazily (see `lazy.rs`): nothing reads
/// them at install, and Rust calls into them (`__lodeLayoutObservers`) only once an observer
/// observes a target ([`Delivery`]), or when the page calls that function itself.
pub(super) static LAYOUT_OBSERVERS: lazy::Binding = lazy::Binding {
    source: include_str!("layout_observers.js"),
    hooks: &[metrics, validate, gate, visible],
};

/// The built-ins `layout_observers.js` reads while it installs.
const LAYOUT_CAPTURE: &str = r#"(function () {
    "use strict";
    const F = Function.prototype, bind = F.bind.call(F.bind, F.call), M = Map.prototype, O = Object;
    return O.freeze({
        __proto__: null, global: globalThis, Map, WeakMap,
        weakMapGet: bind(WeakMap.prototype.get), weakMapSet: bind(WeakMap.prototype.set),
        mapForEach: bind(M.forEach), mapSet: bind(M.set), mapDelete: bind(M.delete),
        mapClear: bind(M.clear), mapHas: bind(M.has),
        mapSize: bind(O.getOwnPropertyDescriptor(M, "size").get), call: bind(F.call),
        defineProperty: O.defineProperty, rect: bind(Element.prototype.getBoundingClientRect),
        parent: bind(O.getOwnPropertyDescriptor(Node.prototype, "parentElement").get),
        contains: bind(Node.prototype.contains), DOMRectReadOnly, DOMException, TypeError,
        RangeError, freeze: O.freeze, isArray: Array.isArray, Number, isFinite: Number.isFinite,
        sort: bind(Array.prototype.sort), join: bind(Array.prototype.join), min: Math.min,
        max: Math.max, round: Math.round, trim: bind(String.prototype.trim),
        rectData: bind(DOMRectReadOnly.prototype.toJSON), String,
        now: globalThis.performance?.now?.bind(globalThis.performance) ?? (() => 0),
        ratio: O.getOwnPropertyDescriptor(globalThis, "devicePixelRatio").get,
    });
})()"#;
