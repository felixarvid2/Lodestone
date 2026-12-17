//! Event handler attributes and properties (HTML Standard §8.1.8, "Event handlers"): `onclick` and
//! the other `on*` IDL attributes of `HTMLElement`, `Document` and `window`, and the content
//! attributes (`<button onclick="...">`).
//!
//! A handler is a listener (kind [`Cb::Handler`]) of the target it belongs to, created the first
//! time the handler is set or its content attribute is seen, so it keeps its place in the order
//! of listeners. Its value is shared between the IDL attribute and the listener:
//!
//! - [`HandlerValue::Raw`]: a content attribute whose source is not compiled yet. It is compiled
//!   **lazily**, the first time the handler is called or read, as `new Function("event", source)`
//!   (so `event` is in scope; the `with (element)` / form / document scope chain of the standard
//!   is not built, a documented deviation) and then becomes [`HandlerValue::Func`].
//! - A compile error leaves the handler `null` (reported as below).
//! - Each value keeps an [`Origin`] (see [`events::report_listener_exception`]): a function
//!   assigned to an `on*` property has the script location of the assignment, and its errors
//!   follow the origin of the function's code when it can be told (`crate::origin`); a content
//!   attribute has the document's URL and is muted only when it was set, or first seen, while a
//!   muted script ran, and its compiled handler keeps that origin. The origin belongs to the
//!   value, not to the listener slot, so a muted script that replaces the page's handler is
//!   muted. A compile error found by a dispatch is reported at `window` under the attribute's
//!   origin; one found by the IDL getter goes to the host only.
//! - The page's policy decides whether inline handlers may be compiled
//!   ([`crate::JsContext::set_inline_handlers_allowed`]): inline handlers are inline script, the
//!   same `'unsafe-inline'` rule as `<script>`. A blocked handler is left `null` and reported
//!   through [`crate::EventReports::handler_blocked`]; the host decides how often to tell the
//!   page.
//! - A handler that returns `false` cancels the event (not for events where HTML says otherwise:
//!   `error`, `beforeunload`, `mouseover`, none of which is dispatched here).
//!
//! Events with a handler attribute: [`HANDLER_EVENTS`]. `<body>` reflects `load`, `focus` and
//! `blur` to `window`, as HTML says. Setting or removing a content attribute with `setAttribute`
//! or `removeAttribute` replaces or clears the handler ([`attribute_changed`]).

use std::cell::Cell;
use std::rc::Rc;

use boa_engine::property::{Attribute, PropertyDescriptor};
use boa_engine::{Context, JsObject, JsResult, JsString, JsValue, NativeFunction, js_string};
use boa_gc::{Finalize, Gc, GcRefCell, Trace};
use lode_dom::{Document, Namespace, NodeData, NodeId};

use super::events::{self, Cb, Listener, MAX_LISTENERS_TOTAL, Origin, Recv, Tk};
use super::{Builder, Shared, illegal, read};

/// The events that have `on*` handlers here (the ones the host dispatches).
pub const HANDLER_EVENTS: &[&str] = &[
    "click",
    "beforetoggle",
    "toggle",
    "cancel",
    "close",
    "gotpointercapture",
    "lostpointercapture",
    "pointerlockchange",
    "pointerlockerror",
    "compositionstart",
    "compositionupdate",
    "compositionend",
    "keypress",
    "pointerdown",
    "pointermove",
    "pointerover",
    "pointerout",
    "pointerenter",
    "pointerleave",
    "mouseover",
    "mouseout",
    "mouseenter",
    "mouseleave",
    "auxclick",
    "pointerup",
    "focusin",
    "focusout",
    "dblclick",
    "contextmenu",
    "wheel",
    "mousedown",
    "mouseup",
    "mousemove",
    "keydown",
    "keyup",
    "focus",
    "blur",
    "input",
    "change",
    "beforeinput",
    "copy",
    "cut",
    "paste",
    "dragstart",
    "drag",
    "dragenter",
    "dragover",
    "dragleave",
    "drop",
    "dragend",
    "beforeprint",
    "afterprint",
    "fullscreenerror",
    "fullscreenchange",
    "unhandledrejection",
    "rejectionhandled",
    "invalid",
    "formdata",
    "submit",
    "reset",
    "load",
    "error",
    "pageshow",
    "pagehide",
    "beforeunload",
    "unload",
    "popstate",
    "hashchange",
    "message",
    "resize",
    "scroll",
    "scrollend",
    "visibilitychange",
    "online",
    "offline",
    "touchstart",
    "touchmove",
    "touchend",
    "touchcancel",
    "select",
    "command",
    "beforematch",
    "emptied",
    "loadstart",
    "securitypolicyviolation",
    "gamepadconnected",
    "gamepaddisconnected",
    "selectionchange",
    "readystatechange",
];

/// The handler attributes of `<body>` that belong to `window`.
const BODY_EVENTS: &[&str] = &[
    "load",
    "focus",
    "blur",
    "pageshow",
    "pagehide",
    "beforeunload",
    "unload",
    "popstate",
    "hashchange",
    "message",
    "resize",
];

/// Whether `name` (lower case) is the content attribute of an event handler, for example
/// `onclick`: the host uses it to see whether a document needs a script context at all.
pub fn is_handler_attribute(name: &str) -> bool {
    handler_type(name).is_some()
}

/// The event type of the handler content attribute `name`.
pub(super) fn handler_type(name: &str) -> Option<&'static str> {
    let rest = name.get(..2).filter(|p| p.eq_ignore_ascii_case("on"))?;
    let rest = &name[rest.len()..];
    HANDLER_EVENTS
        .iter()
        .copied()
        .find(|t| t.eq_ignore_ascii_case(rest))
}

/// The value of an event handler.
#[derive(Clone, Trace, Finalize)]
pub(super) enum HandlerValue {
    /// `null`.
    None,
    /// A function assigned to the IDL attribute, with the location of the assignment. Its
    /// errors follow the origin of its code ([`call_origin`]).
    Func(JsObject, Origin),
    /// A compiled content attribute: the host compiled it, so it keeps the attribute's origin.
    Compiled(JsObject, Origin),
    /// An uncompiled content attribute.
    Raw(String, Origin),
}

/// The origin of a handler's value (unknown for `null`).
pub(super) fn origin(cell: &Gc<GcRefCell<HandlerValue>>) -> Origin {
    match &*cell.borrow() {
        HandlerValue::None => Origin::default(),
        HandlerValue::Func(_, o) | HandlerValue::Compiled(_, o) | HandlerValue::Raw(_, o) => {
            o.clone()
        }
    }
}

/// The origin errors of calling the handler's function `f` are reported with: the attribute's
/// for a compiled content attribute, else the origin of the function's code (see
/// `crate::origin`), with the assignment's location for code that cannot be told.
pub(super) fn call_origin(
    ctx: &Context,
    cell: &Gc<GcRefCell<HandlerValue>>,
    f: &JsObject,
) -> Origin {
    let assigned = match &*cell.borrow() {
        HandlerValue::Func(_, o) => Some(o.0.clone()),
        _ => None,
    };
    match assigned {
        Some(location) => Origin(crate::origin::resolve(ctx, f, location)),
        None => origin(cell),
    }
}

/// The origin of a content attribute set or seen now: the document's URL, muted when a muted
/// script is running. `known` is false for an attribute set by script with no known location.
fn content_origin(shared: &Shared, known: bool) -> Origin {
    let current = shared.events.current_location();
    if let Some(l) = current.as_ref().filter(|l| l.muted) {
        return Origin(Some(l.clone()));
    }
    if current.is_none() && !known {
        return Origin(None);
    }
    let filename = super::navigation::document_url(shared)
        .map(|u| u.to_string())
        .unwrap_or_default();
    Origin(Some(crate::event_loop::ScriptLocation {
        filename: Rc::from(filename),
        muted: false,
    }))
}

/// A handler listener for `ty`.
fn new_handler(ty: &str, v: HandlerValue) -> Listener {
    Listener {
        ty: Rc::from(ty),
        cb: Cb::Handler(Gc::new(GcRefCell::new(v))),
        capture: false,
        once: false,
        passive: false,
        removed: Rc::new(Cell::new(false)),
        // Handlers keep their origin with the value.
        origin: Origin::default(),
    }
}

fn handler_cell(list: &[Listener], ty: &str) -> Option<Gc<GcRefCell<HandlerValue>>> {
    list.iter().find_map(|l| match &l.cb {
        Cb::Handler(c) if &*l.ty == ty => Some(c.clone()),
        _ => None,
    })
}

/// Whose handler list the handler `ty` of `node` belongs to: `window` for the reflected events of
/// `<body>`, else the node.
fn owner(doc: &Document, node: NodeId, ty: &str) -> Tk {
    let body = doc
        .element(node)
        .is_some_and(|e| e.namespace == Namespace::Html && e.name == "body");
    if body && BODY_EVENTS.contains(&ty) {
        Tk::Window
    } else {
        Tk::Node(node)
    }
}

/// The handler content attributes of `<body>` and of `node`, in attribute order, as
/// `(type, source)`.
fn attrs_of(doc: &Document, id: NodeId) -> Vec<(&'static str, String)> {
    let Some(e) = doc.element(id) else {
        return Vec::new();
    };
    if e.namespace != Namespace::Html {
        return Vec::new();
    }
    e.attrs
        .iter()
        .filter(|a| a.prefix.is_none())
        .filter_map(|a| handler_type(&a.name).map(|t| (t, a.value.clone())))
        .collect()
}

/// Creates the handler listeners of the content attributes the target `k` has and that were not
/// seen yet, in attribute order. For `window` the attributes are the `<body>`'s. Creates no
/// entry when there is nothing to add.
pub(super) fn materialize(shared: &Rc<Shared>, k: Tk) {
    let items: Vec<(&'static str, String)> = {
        let Ok(doc) = shared.doc() else { return };
        match k {
            Tk::Node(id) => attrs_of(&doc, id)
                .into_iter()
                .filter(|(t, _)| owner(&doc, id, t) == Tk::Node(id))
                .collect(),
            Tk::Window => doc
                .body()
                .map(|b| {
                    attrs_of(&doc, b)
                        .into_iter()
                        .filter(|(t, _)| BODY_EVENTS.contains(t))
                        .collect()
                })
                .unwrap_or_default(),
        }
    };
    if items.is_empty() {
        return;
    }
    // Attributes from the parser are the document's own markup.
    let origin = content_origin(shared, true);
    let mut added = 0usize;
    {
        let mut map = shared.events.store_map().borrow_mut();
        let total = shared.events.total();
        let entry = map.entry(k).or_default();
        for (ty, src) in items {
            if total + added >= MAX_LISTENERS_TOTAL
                || entry.list.len() >= events::MAX_LISTENERS_PER_TARGET
            {
                break;
            }
            if handler_cell(&entry.list, ty).is_some() {
                continue;
            }
            entry
                .list
                .push(new_handler(ty, HandlerValue::Raw(src, origin.clone())));
            added += 1;
        }
        if entry.list.is_empty() {
            map.remove(&k);
        }
    }
    shared.events.add_total(added);
}

/// Before the listeners of `recv` for `ty` are read for a dispatch: sees to it that content
/// attributes that were never looked at have their handler listener.
pub(super) fn ensure_for_dispatch(shared: &Rc<Shared>, recv: &Recv, ty: &str) {
    if !HANDLER_EVENTS.contains(&ty) {
        return;
    }
    let Recv::Key(k) = recv else { return };
    match k {
        Tk::Node(_) => {
            if !shared.events.has_entry(k) {
                materialize(shared, *k);
            }
        }
        Tk::Window => {
            if BODY_EVENTS.contains(&ty)
                && !events::read_list(shared, recv, |l| handler_cell(l, ty).is_some())
            {
                materialize(shared, *k);
            }
        }
    }
}

/// The function a handler listener calls, compiling a content attribute on first use. `None`
/// when the handler is `null` or could not be compiled.
/// Outside a dispatch (the IDL getter) a compile error goes to the host only, muted when the
/// attribute's origin is not the page's: there is no driver here to dispatch the `ErrorEvent`.
pub(super) fn resolve(
    shared: &Rc<Shared>,
    ctx: &mut Context,
    cell: &Gc<GcRefCell<HandlerValue>>,
) -> JsResult<Option<JsObject>> {
    match resolve_for_dispatch(shared, ctx, cell)? {
        Ok(f) => Ok(f),
        Err((error, origin)) => {
            let message = if origin.0.as_ref().is_some_and(|l| !l.muted) {
                match crate::convert_error(boa_engine::JsError::from_opaque(error)) {
                    crate::JsError::Thrown(m) => m,
                    other => other.to_string(),
                }
            } else {
                events::MUTED_MESSAGE.to_owned()
            };
            shared.events.report_error(message);
            Ok(None)
        }
    }
}

/// The function a handler listener calls, compiling a content attribute on first use. A compile
/// error is returned with the attribute's origin, for the caller to report at `window` (HTML:
/// "report an exception" when getting the current value of the event handler); the handler is
/// `null` afterwards.
pub(super) fn resolve_for_dispatch(
    shared: &Rc<Shared>,
    ctx: &mut Context,
    cell: &Gc<GcRefCell<HandlerValue>>,
) -> JsResult<Result<Option<JsObject>, (JsValue, Origin)>> {
    let value = cell.borrow().clone();
    match &value {
        HandlerValue::None => Ok(Ok(None)),
        HandlerValue::Func(f, _) | HandlerValue::Compiled(f, _) => Ok(Ok(Some(f.clone()))),
        HandlerValue::Raw(src, origin) => {
            let compiled = compile(shared, ctx, src);
            *cell.borrow_mut() = match &compiled {
                Ok(f) => HandlerValue::Compiled(f.clone(), origin.clone()),
                Err(_) => HandlerValue::None,
            };
            Ok(match compiled {
                Ok(f) => Ok(Some(f)),
                Err(None) => Ok(None),
                Err(Some(error)) => Err((error, origin.clone())),
            })
        }
    }
}

/// `new Function("event", src)` under the page's policy and the context's source limits. A
/// blocked handler is `Err(None)` (reported to the host as blocked), one that does not compile
/// `Err(Some(error))`.
fn compile(shared: &Rc<Shared>, ctx: &mut Context, src: &str) -> Result<JsObject, Option<JsValue>> {
    if !shared.events.inline_allowed() {
        shared.events.report_blocked();
        super::reporting::handler_denied(ctx, src);
        return Err(None);
    }
    let lim = shared.events.limits();
    if src.len() > lim.max_source_bytes
        || !crate::check_nesting(src, lim.max_nesting, lim.max_operator_run)
    {
        let error = boa_engine::JsNativeError::syntax()
            .with_message("an event handler attribute is too large or nests too deeply");
        return Err(boa_engine::JsError::from(error).into_opaque(ctx).ok());
    }
    // The intrinsic constructor: page script cannot replace it.
    let function = ctx.intrinsics().constructors().function().constructor();
    let args = [
        JsValue::from(js_string!("event")),
        JsValue::from(JsString::from(src)),
    ];
    // The host checked the handler source and its own script-src-attr
    // policy above. No page-controlled conversions run on these strings.
    crate::event_loop::compiling_handler(ctx, true);
    let result = function.construct(&args, None, ctx);
    crate::event_loop::compiling_handler(ctx, false);
    result.map_err(|e| match e.clone().into_opaque(ctx) {
        Ok(v) => Some(v),
        // A limit, not a value: the host learns of it, nothing is dispatched.
        Err(_) => {
            shared
                .events
                .report_error(crate::convert_error(e).to_string());
            None
        }
    })
}

/// The `Recv` of the receiver of an IDL handler accessor for `ty` (an element, the document, or
/// `window`).
fn this_handler(this: &JsValue, ty: &str, ctx: &mut Context) -> JsResult<(Recv, Rc<Shared>)> {
    let (recv, shared) = events::this_recv(this, ctx)?;
    match recv {
        Recv::Key(Tk::Window) => Ok((recv, shared)),
        Recv::Key(Tk::Node(id)) => {
            let owner = read(&shared, id, |d| {
                matches!(d.data(id), NodeData::Document | NodeData::Element(_))
                    .then(|| owner(d, id, ty))
            })?
            .ok_or_else(illegal)?;
            Ok((Recv::Key(owner), shared))
        }
        Recv::Obj(_) => Err(illegal()),
    }
}

/// Whether a private binding's own `EventTarget` has any listener or event handler now
/// (XMLHttpRequest's "upload listener flag", sampled at `send()`). Native, so no page
/// override of `addEventListener` or the handler accessors can hide a registration.
pub(super) fn target_listened(
    _: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let target = args.first().ok_or_else(illegal)?;
    let (recv, shared) = events::this_recv(target, ctx)?;
    if !matches!(recv, Recv::Obj(_)) {
        return Err(illegal());
    }
    Ok(events::read_list(&shared, &recv, |list| list.iter().any(|l| !l.removed.get())).into())
}

/// Private bindings supply their own branded, non-node
/// EventTarget and a fixed event name. They have no content attributes.
/// Removing a handler frees its slot, even during dispatch.
pub(super) fn target_handler(
    _: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let [target, name, values @ ..] = args else {
        return Err(illegal());
    };
    let (recv, shared) = events::this_recv(target, ctx)?;
    if !matches!(recv, Recv::Obj(_)) {
        return Err(illegal());
    }
    let ty = name
        .as_string()
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    if values.is_empty() {
        return read_handler(&shared, &recv, &ty, ctx);
    }
    if let Some(f) = values[0].as_callable() {
        let value = HandlerValue::Func(f, Origin(shared.events.current_location()));
        return write_handler(&shared, &recv, &ty, value);
    }
    let removed = events::read_list(&shared, &recv, |listeners| {
        listeners
            .iter()
            .find(|l| *l.ty == ty && matches!(l.cb, Cb::Handler(_)))
            .map(|l| l.removed.clone())
    });
    if let Some(flag) = removed {
        events::remove_listener(&shared, &recv, &flag);
    }
    Ok(JsValue::undefined())
}

fn handler_get(ty: &'static str, this: &JsValue, ctx: &mut Context) -> JsResult<JsValue> {
    let (recv, shared) = this_handler(this, ty, ctx)?;
    ensure_for_dispatch(&shared, &recv, ty);
    read_handler(&shared, &recv, ty, ctx)
}

fn read_handler(
    shared: &Rc<Shared>,
    recv: &Recv,
    ty: &str,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let cell = events::read_list(shared, recv, |l| handler_cell(l, ty));
    match cell {
        None => Ok(JsValue::null()),
        Some(c) => Ok(resolve(shared, ctx, &c)?.map_or_else(JsValue::null, JsValue::from)),
    }
}

fn handler_set(
    ty: &'static str,
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let (recv, shared) = this_handler(this, ty, ctx)?;
    // Not callable (including every primitive) means `null` (`[LegacyTreatNonObjectAsNull]`).
    let value = match args.first().and_then(JsValue::as_callable) {
        Some(f) => HandlerValue::Func(f, Origin(shared.events.current_location())),
        None => HandlerValue::None,
    };
    ensure_for_dispatch(&shared, &recv, ty);
    write_handler(&shared, &recv, ty, value)
}

fn write_handler(
    shared: &Rc<Shared>,
    recv: &Recv,
    ty: &str,
    value: HandlerValue,
) -> JsResult<JsValue> {
    let existing = events::read_list(shared, recv, |l| handler_cell(l, ty));
    match existing {
        Some(c) => *c.borrow_mut() = value,
        None if matches!(value, HandlerValue::None) => {}
        None => events::push_listener(shared, recv, new_handler(ty, value))?,
    }
    Ok(JsValue::undefined())
}

/// The `on*` accessors of `HTMLElement.prototype` and `Document.prototype`.
pub(super) fn handler_members(b: &mut Builder<'_>) {
    let realm = b.context().realm().clone();
    for ty in HANDLER_EVENTS.iter().copied() {
        let get = NativeFunction::from_copy_closure(move |this, _, ctx| handler_get(ty, this, ctx))
            .to_js_function(&realm);
        let set = NativeFunction::from_copy_closure(move |this, args, ctx| {
            handler_set(ty, this, args, ctx)
        })
        .to_js_function(&realm);
        b.accessor(
            JsString::from(format!("on{ty}")),
            Some(get),
            Some(set),
            Attribute::CONFIGURABLE | Attribute::ENUMERABLE,
        );
    }
}

/// The `on*` accessors of `window` (own properties of the global object).
pub(super) fn install_window(ctx: &mut Context, global: &JsObject) -> JsResult<()> {
    let realm = ctx.realm().clone();
    for ty in HANDLER_EVENTS.iter().copied() {
        let get = NativeFunction::from_copy_closure(move |this, _, ctx| handler_get(ty, this, ctx))
            .to_js_function(&realm);
        let set = NativeFunction::from_copy_closure(move |this, args, ctx| {
            handler_set(ty, this, args, ctx)
        })
        .to_js_function(&realm);
        global.define_property_or_throw(
            JsString::from(format!("on{ty}")),
            PropertyDescriptor::builder()
                .get(get)
                .set(set)
                .enumerable(true)
                .configurable(true),
            ctx,
        )?;
    }
    Ok(())
}

/// `setAttribute` / `removeAttribute` changed `name` of element `id` (`value` is `None` for a
/// removal): a handler content attribute replaces or clears the handler. Call it after the
/// document borrow is released.
pub(super) fn attribute_changed(shared: &Rc<Shared>, id: NodeId, name: &str, value: Option<&str>) {
    if !shared.scripting() {
        return;
    }
    let Some(ty) = handler_type(name) else { return };
    let target = {
        let Ok(doc) = shared.doc() else { return };
        match doc.element(id) {
            Some(e) if e.namespace == Namespace::Html => owner(&doc, id, ty),
            _ => return,
        }
    };
    let recv = Recv::Key(target);
    let origin = content_origin(shared, false);
    let existing = events::read_list(shared, &recv, |l| handler_cell(l, ty));
    match (existing, value) {
        (Some(c), Some(v)) => *c.borrow_mut() = HandlerValue::Raw(v.to_owned(), origin),
        (Some(c), None) => *c.borrow_mut() = HandlerValue::None,
        (None, None) => {}
        (None, Some(v)) => {
            // First: the other attributes of the element keep their place before this one.
            ensure_for_dispatch(shared, &recv, ty);
            let existing = events::read_list(shared, &recv, |l| handler_cell(l, ty));
            match existing {
                Some(c) => *c.borrow_mut() = HandlerValue::Raw(v.to_owned(), origin),
                None => {
                    let _ = events::push_listener(
                        shared,
                        &recv,
                        new_handler(ty, HandlerValue::Raw(v.to_owned(), origin)),
                    );
                }
            }
        }
    }
}
