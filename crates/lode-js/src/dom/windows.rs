//! Other windows: `parent`, `top`, `frames`, `length`, `HTMLIFrameElement.contentWindow`,
//! `postMessage` and the `message` event.
//!
//! Every window runs in a context of its own. The documents of a page that have one origin share
//! an engine ([`Agent`](crate::Agent)), and there another window is a *name* for the other
//! document's global object (see [`names`]): `contentWindow`, `contentDocument`, `parent`, `top`
//! and `frameElement` give the real objects.
//!
//! A window of another origin is a *stub*, as every other window is for a context without an
//! agent: a frozen object with a `null` prototype that holds only the host's id of that window
//! and has only the members a cross-origin window has in a browser that script can use here:
//! `postMessage`, `parent`, `top`, `self`, `window`, `frames`, `length`, `closed` and a
//! `location`. The location of a window of this document's own origin can be read (strings, no
//! object of the other context); every other throws `SecurityError`. Setting it navigates the
//! frame of an `iframe` of this document, and no other window. Anything else reads as `undefined`
//! (a browser throws `SecurityError`), except the `document` of a frame that has loaded nothing
//! and runs no scripts (see [`blank`]). Stubs are cached per id, so
//! `event.source === iframe.contentWindow` holds.
//!
//! `postMessage` copies the message as plain data (the history-state copy: no functions, DOM
//! nodes or accessors, with a separate port transfer list) and hands it with the parsed `targetOrigin` to the
//! [`WindowsHost`]. The host owns everything else: which window an id stands for, the origin
//! check at delivery, and the delivery itself as a task of the target's own event loop (the host
//! dispatches a `message` [`HostEvent`](super::HostEvent) with a [`MessageEventInit`]).

pub(super) mod blank;
pub(crate) mod names;

use std::{collections::HashMap, ops::Range, rc::Rc};

use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue, NativeFunction, js_string,
    object::{IntegrityLevel, ObjectInitializer},
    property::{Attribute, PropertyDescriptor},
};
use lode_dom::NodeId;
use url::{Position, Url};

use super::navigation::Other;
use super::{
    Builder, Shared, events, getter,
    navigation::state::{HistoryState, MAX_DATA_BYTES},
};

/// The host's name for a window: the same for all documents a frame shows.
pub type WindowId = u64;

/// Stubs one context keeps (those of closed windows are dropped first); past this, a stub is
/// made afresh each time (identity is lost).
const MAX_STUBS: usize = 256;

/// The `targetOrigin` of a `postMessage` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetOrigin {
    /// `"*"`: any origin.
    Any,
    /// `"/"` (and the default): the sender's own origin.
    Sender,
    /// An absolute URL: its origin.
    Url(Url),
}

/// A message: a plain-data copy made in the sender's context, read in the target's.
#[derive(Clone, Debug)]
pub struct Message(
    pub(super) HistoryState,
    pub(super) Vec<u64>,
    Option<(u64, bool)>,
);

impl Message {
    pub fn ports(&self) -> &[u64] {
        &self.1
    }
    pub fn route(&self) -> Option<(u64, bool)> {
        self.2
    }
    pub fn to(mut self, id: u64, broadcast: bool) -> Self {
        self.2 = Some((id, broadcast));
        self
    }
    pub(super) fn with_ports(data: HistoryState, ports: Vec<u64>) -> Self {
        Self(data, ports, None)
    }
    /// The same message with these numbers for its ports.
    pub(super) fn with(mut self, ports: Vec<u64>) -> Self {
        self.1 = ports;
        self
    }
    /// The value, with `ports` for the ports it transfers.
    pub(super) fn read(&self, ports: &[JsObject], ctx: &mut Context) -> JsResult<JsValue> {
        self.0.read_with_ports(ctx, ports)
    }
    /// What the copy counts for in the budgets, about its size in bytes.
    pub fn charge(&self) -> usize {
        self.0.charge()
    }
    /// The message as a window of another origin gets it.
    pub fn for_other_origin(self) -> Self {
        match self.0.holds_module() {
            true => Self(HistoryState::unreadable(), self.1, self.2),
            false => self,
        }
    }
    fn same(&self, other: &Message) -> bool {
        self.0.same(&other.0)
    }
}

/// What a `message` event carries: the data, the sender's origin as script sees it (`"null"`
/// for an opaque origin) and the sender's window.
#[derive(Clone, Debug)]
pub struct MessageEventInit {
    pub data: Message,
    pub origin: String,
    pub source: Option<WindowId>,
}

impl PartialEq for MessageEventInit {
    fn eq(&self, other: &Self) -> bool {
        self.data.same(&other.data) && self.origin == other.origin && self.source == other.source
    }
}

/// Makes the document of a frame while the script runs that asks for it (see
/// [`crate::EventLoop::new_within`]).
pub type BlankFrame = Box<dyn FnOnce(&mut crate::Entry<'_>)>;

/// The host's side: the window tree as one context may see it, and the outbox.
pub trait WindowsHost {
    fn secure_context(&self) -> bool {
        false
    }
    fn open_ports(&self, _name: Option<String>) -> Option<(u64, u64)> {
        None
    }
    fn start_port(&self, _id: u64) {}
    fn close_port(&self, _id: u64) {}
    fn send_port(&self, _id: u64, _message: Message) {}
    fn receive_ports(&self, _ports: &[u64]) -> bool {
        false
    }
    /// Reserve one page-wide simple dialog slot.
    fn permission(
        &self,
        _request: super::permissions::Request,
        _emit: &dyn Fn(String),
    ) -> super::permissions::Decision {
        super::permissions::Decision::Deny
    }
    fn has_permission_handler(&self) -> bool {
        false
    }
    fn reserve_dialog(&self) -> bool {
        false
    }
    /// HTML "activation notification": a trusted activation-triggering input event was
    /// dispatched in this context. Returns `false` when the host does not track activation, and
    /// the context then keeps its own, local to it.
    fn notify_activation(&self) -> bool {
        false
    }
    /// This window's (transient, sticky) activation, when the host tracks activation.
    fn activation(&self) -> Option<(bool, bool)> {
        None
    }
    /// HTML "consume user activation": whether this window had transient activation, which is
    /// then consumed in every window of its top-level window's tree. `None` when the host does
    /// not track activation.
    fn consume_activation(&self) -> Option<bool> {
        None
    }
    /// This context's own window.
    fn own(&self) -> WindowId;
    /// The parent of `id`; `None` for the top-level window and for a window that is gone.
    fn parent_of(&self, id: WindowId) -> Option<WindowId>;
    /// The top-level window.
    fn top(&self) -> WindowId;
    /// How many frames `id` has (`window.length`).
    fn length_of(&self, id: WindowId) -> usize;
    /// Whether `id` is gone (its frame was removed, or the document its frame was in).
    fn closed(&self, id: WindowId) -> bool;
    /// The window of the frame that the `iframe` element `iframe` of this document shows.
    fn content_window(&self, iframe: NodeId) -> Option<WindowId>;
    /// The `iframe` element of this document that shows the window `id`.
    fn frame_of(&self, _id: WindowId) -> Option<NodeId> {
        None
    }
    /// Whether this context's document is still the one that its window shows.
    fn is_current(&self) -> bool {
        true
    }
    /// The `iframe` element in the parent's document that shows this window.
    fn frame_element(&self) -> Option<NodeId> {
        None
    }
    /// What makes the document that the `iframe` element `iframe` of this document, which is
    /// `doc`, shows before anything is loaded in it. `None` when it has one, or is not to have one
    /// that scripts reach: it loads something else, or has another origin.
    fn blank_frame(&self, _iframe: NodeId, _doc: &lode_dom::Document) -> Option<BlankFrame> {
        None
    }
    /// The document URL of the window `id`, when its origin is this window's own.
    fn url_of(&self, _id: WindowId) -> Option<Url> {
        None
    }
    /// Queues `message` for `target`. The host checks `target_origin` against the target's
    /// origin when it delivers, and drops what it cannot deliver.
    fn post(&self, target: WindowId, target_origin: TargetOrigin, message: Message);
}

/// The context's windows host and its cached stubs.
#[derive(Default)]
pub(super) struct Windows {
    host: Option<Rc<dyn WindowsHost>>,
    stubs: HashMap<WindowId, JsObject>,
    blank: Vec<blank::Blank>,
}

impl Windows {
    /// Lets go of every object, before the context is dropped.
    pub(super) fn close(&mut self) {
        self.stubs.clear();
        self.blank.clear();
    }
}

pub(super) fn host_of(s: &Shared) -> Option<Rc<dyn WindowsHost>> {
    s.windows.borrow().host.clone()
}

/// `window` for this context's own id, a name or a stub for any other.
fn window_value(s: &Shared, id: WindowId, ctx: &mut Context) -> JsResult<JsValue> {
    let Some(host) = host_of(s) else {
        return Ok(JsValue::null());
    };
    if id == host.own() {
        return Ok(s.events.window().clone().into());
    }
    match names::names(ctx) {
        Some(names) => names.window(id, ctx).map(Into::into),
        None => stub_of(s, id, ctx).map(Into::into),
    }
}

/// The stub that stands for the window `id` for the scripts of `s`.
fn stub_of(s: &Shared, id: WindowId, ctx: &mut Context) -> JsResult<JsObject> {
    if let Some(stub) = s.windows.borrow().stubs.get(&id) {
        return Ok(stub.clone());
    }
    let stub = stub(id, ctx)?;
    let Some(host) = host_of(s) else {
        return Ok(stub);
    };
    let mut windows = s.windows.borrow_mut();
    if windows.stubs.len() >= MAX_STUBS {
        // Ids are never reused: a closed window's stub is never asked for by id again.
        windows.stubs.retain(|id, _| !host.closed(*id));
    }
    if windows.stubs.len() < MAX_STUBS {
        windows.stubs.insert(id, stub.clone());
    }
    Ok(stub)
}

fn stub_getter(
    ctx: &mut Context,
    id: WindowId,
    f: fn(&Shared, WindowId, &mut Context) -> JsResult<JsValue>,
) -> boa_engine::object::builtins::JsFunction {
    NativeFunction::from_copy_closure(move |_, _, ctx| {
        let s = events::shared_of(ctx)?;
        f(&s, id, ctx)
    })
    .to_js_function(ctx.realm())
}

/// `f(url)` navigates the window `id`.
fn navigator(id: WindowId) -> NativeFunction {
    NativeFunction::from_copy_closure(move |_, args, ctx| {
        let s = events::shared_of(ctx)?;
        let url = args
            .first()
            .ok_or_else(|| super::type_error("a URL is required"))?;
        let other = host_of(&s).and_then(|h| match h.frame_of(id) {
            Some(iframe) => Some(Other::Frame(iframe)),
            None if id == h.top() => Some(Other::Top),
            None => (h.parent_of(h.own()) == Some(id)).then_some(Other::Parent),
        });
        super::navigation::navigate_other(&s, other, url, ctx)
    })
}

/// The parts of a window's URL that its `location` has besides `href`.
const URL_PARTS: [(&str, Range<Position>); 8] = [
    ("protocol", Position::BeforeScheme..Position::BeforeUsername),
    ("host", Position::BeforeHost..Position::AfterPort),
    ("hostname", Position::BeforeHost..Position::AfterHost),
    ("port", Position::BeforePort..Position::AfterPort),
    ("pathname", Position::BeforePath..Position::AfterPath),
    ("search", Position::AfterPath..Position::AfterQuery),
    ("hash", Position::AfterQuery..Position::AfterFragment),
    ("origin", Position::BeforeScheme..Position::BeforeScheme),
];

/// The `location` of the window `id`: a same-origin one can be read, every one can be set.
fn location_stub(id: WindowId, ctx: &mut Context) -> JsResult<JsObject> {
    let url = move |ctx: &mut Context| -> JsResult<Url> {
        let s = events::shared_of(ctx)?;
        host_of(&s)
            .and_then(|h| h.url_of(id))
            .ok_or_else(|| s.exc("SecurityError", "the location of a cross-origin window"))
    };
    let read = move || {
        NativeFunction::from_copy_closure(move |_, _, ctx| {
            Ok(JsString::from(url(ctx)?.as_str()).into())
        })
    };
    let href = read().to_js_function(ctx.realm());
    let set = navigator(id).to_js_function(ctx.realm());
    let parts: Vec<_> = (0..URL_PARTS.len())
        .map(|i| {
            let part = NativeFunction::from_copy_closure(move |_, _, ctx| {
                let url = url(ctx)?;
                let (name, range) = &URL_PARTS[i];
                Ok(match *name {
                    "origin" => JsString::from(url.origin().ascii_serialization()),
                    // The scheme with its colon, without the slashes after it.
                    "protocol" => JsString::from(format!("{}:", url.scheme())),
                    // An empty query or fragment has no `?` or `#` here.
                    "search" | "hash" if url[range.clone()].len() == 1 => JsString::default(),
                    _ => JsString::from(&url[range.clone()]),
                }
                .into())
            });
            (URL_PARTS[i].0, part.to_js_function(ctx.realm()))
        })
        .collect();
    let mut init = ObjectInitializer::new(ctx);
    init.function(navigator(id), js_string!("replace"), 1);
    init.function(navigator(id), js_string!("assign"), 1);
    init.function(read(), js_string!("toString"), 0);
    init.accessor(
        js_string!("href"),
        Some(href),
        Some(set),
        Attribute::ENUMERABLE,
    );
    for (name, part) in parts {
        init.accessor(
            JsString::from(name),
            Some(part),
            None,
            Attribute::ENUMERABLE,
        );
    }
    let object = init.build();
    object.set_prototype_of(None, ctx)?;
    object.set_integrity_level(IntegrityLevel::Frozen, ctx)?;
    Ok(object)
}

/// The stub for the window `id`.
fn stub(id: WindowId, ctx: &mut Context) -> JsResult<JsObject> {
    let post = NativeFunction::from_copy_closure(move |_, args, ctx| post_message(id, args, ctx));
    let parent = stub_getter(ctx, id, |s, id, ctx| {
        let Some(host) = host_of(s) else {
            return Ok(JsValue::null());
        };
        match host.parent_of(id) {
            Some(parent) => window_value(s, parent, ctx),
            None => window_value(s, id, ctx),
        }
    });
    let top = stub_getter(ctx, id, |s, id, ctx| {
        let Some(host) = host_of(s) else {
            return Ok(JsValue::null());
        };
        if host.closed(id) {
            return Ok(JsValue::null());
        }
        window_value(s, host.top(), ctx)
    });
    let this = stub_getter(ctx, id, window_value);
    let length = stub_getter(ctx, id, |s, id, _| {
        Ok(host_of(s).map_or(0, |h| h.length_of(id)).into())
    });
    let closed = stub_getter(ctx, id, |s, id, _| {
        let Some(host) = host_of(s) else {
            return Ok(true.into());
        };
        // The host hears of a frame that was taken out only after the script.
        let taken_out = match host.frame_of(id) {
            Some(iframe) => !connected(s, iframe)?,
            None => false,
        };
        Ok((taken_out || host.closed(id)).into())
    });
    let document = stub_getter(ctx, id, |s, id, ctx| {
        let iframe = host_of(s).and_then(|h| h.frame_of(id));
        let document = match iframe {
            Some(iframe) => blank::document(s, iframe, ctx)?,
            None => JsValue::null(),
        };
        Ok(if document.is_null() {
            JsValue::undefined()
        } else {
            document
        })
    });
    let location = location_stub(id, ctx)?;
    let set_location = navigator(id).to_js_function(ctx.realm());
    let get_location = NativeFunction::from_copy_closure_with_captures(
        |_, _, l, _| Ok(l.clone().into()),
        location,
    )
    .to_js_function(ctx.realm());
    let flags = Attribute::ENUMERABLE;
    let mut init = ObjectInitializer::new(ctx);
    init.accessor(
        js_string!("location"),
        Some(get_location),
        Some(set_location),
        flags,
    );
    init.function(post, js_string!("postMessage"), 1);
    init.accessor(js_string!("parent"), Some(parent), None, flags)
        .accessor(js_string!("top"), Some(top), None, flags)
        .accessor(js_string!("self"), Some(this.clone()), None, flags)
        .accessor(js_string!("window"), Some(this.clone()), None, flags)
        .accessor(js_string!("frames"), Some(this), None, flags)
        .accessor(js_string!("length"), Some(length), None, flags)
        .accessor(js_string!("closed"), Some(closed), None, flags)
        .accessor(js_string!("document"), Some(document), None, flags);
    let object = init.build();
    object.set_prototype_of(None, ctx)?;
    object.set_integrity_level(IntegrityLevel::Frozen, ctx)?;
    Ok(object)
}

/// `postMessage(message, targetOrigin)` or `postMessage(message, { targetOrigin })` to `target`.
fn post_message(target: WindowId, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = events::shared_of(ctx)?;
    let message = args.first().cloned().unwrap_or_default();
    let target_origin = match args.get(1) {
        None => js_string!("/"),
        Some(v) if v.is_object() => {
            let value = v
                .as_object()
                .expect("object")
                .get(js_string!("targetOrigin"), ctx)?;
            if value.is_undefined() {
                js_string!("/")
            } else {
                value.to_string(ctx)?
            }
        }
        Some(v) if v.is_undefined() => js_string!("/"),
        Some(v) => v.to_string(ctx)?,
    };
    let target_origin = match target_origin.to_std_string_lossy().as_str() {
        "*" => TargetOrigin::Any,
        "/" => TargetOrigin::Sender,
        text => TargetOrigin::Url(
            Url::parse(text)
                .map_err(|_| s.exc("SyntaxError", format!("invalid targetOrigin {text:?}")))?,
        ),
    };
    let list = if let Some(o) = args.get(1).and_then(JsValue::as_object) {
        o.get(js_string!("transfer"), ctx)?
    } else {
        args.get(2).cloned().unwrap_or_default()
    };
    let data = super::channels::copy(&s, &message, &list, None, MAX_DATA_BYTES, ctx)?;
    if let Some(host) = host_of(&s) {
        host.post(target, target_origin, data);
    }
    Ok(JsValue::undefined())
}

/// Defines an accessor on the global object. A `replaceable` one (WebIDL `[Replaceable]`:
/// `parent`, `frames`, `length`) becomes a plain data property when script assigns to it, so
/// that `var frames = 0` in a page script works as in a browser; `top` ignores assignments.
pub(super) fn global_getter(
    ctx: &mut Context,
    name: &'static str,
    replaceable: bool,
    get: fn(&Shared, &mut Context) -> JsResult<JsValue>,
) -> JsResult<()> {
    let f = NativeFunction::from_copy_closure(move |_, _, ctx| {
        let s = events::shared_of(ctx)?;
        get(&s, ctx)
    })
    .to_js_function(ctx.realm());
    let mut descriptor = PropertyDescriptor::builder()
        .get(f)
        .enumerable(true)
        .configurable(true);
    if replaceable {
        let set = NativeFunction::from_copy_closure(move |_, args, ctx| {
            let value = args.first().cloned().unwrap_or_default();
            ctx.global_object().define_property_or_throw(
                JsString::from(name),
                PropertyDescriptor::builder()
                    .value(value)
                    .writable(true)
                    .enumerable(true)
                    .configurable(true),
                ctx,
            )?;
            Ok(JsValue::undefined())
        })
        .to_js_function(ctx.realm());
        descriptor = descriptor.set(set);
    }
    ctx.global_object()
        .define_property_or_throw(JsString::from(name), descriptor, ctx)?;
    Ok(())
}

fn install(ctx: &mut Context) -> JsResult<()> {
    global_getter(ctx, "parent", true, |s, ctx| {
        let Some(host) = host_of(s) else {
            return Ok(ctx.global_this().into());
        };
        let own = host.own();
        window_value(s, host.parent_of(own).unwrap_or(own), ctx)
    })?;
    global_getter(ctx, "top", false, |s, ctx| match host_of(s) {
        Some(host) => window_value(s, host.top(), ctx),
        None => Ok(ctx.global_this().into()),
    })?;
    global_getter(ctx, "frames", true, |_, ctx| Ok(ctx.global_this().into()))?;
    global_getter(ctx, "length", true, |s, _| {
        let Some(host) = host_of(s) else {
            return Ok(0.into());
        };
        // Those the host has not come to yet count too.
        let frames = s.doc.try_borrow().map(|d| s.names.frames(&d));
        Ok(frames.unwrap_or_else(|_| host.length_of(host.own())).into())
    })?;
    let post = NativeFunction::from_copy_closure(|_, args, ctx| {
        let s = events::shared_of(ctx)?;
        let Some(host) = host_of(&s) else {
            return Ok(JsValue::undefined());
        };
        // `frame.postMessage(…)` is this function when the frame is of the same agent, and the
        // sender is who calls.
        let target = host.own();
        let caller = ctx.script_realm().filter(|realm| !ctx.is_realm(realm));
        caller
            .and_then(|realm| ctx.in_realm(&realm, |ctx| post_message(target, args, ctx)))
            .unwrap_or_else(|| post_message(target, args, ctx))
    })
    .to_js_function(ctx.realm());
    ctx.global_object().define_property_or_throw(
        js_string!("postMessage"),
        PropertyDescriptor::builder()
            .value(post)
            .writable(true)
            .enumerable(true)
            .configurable(true),
        ctx,
    )?;
    Ok(())
}

fn iframe_attribute(this: &JsValue, name: &str) -> JsResult<JsValue> {
    let (id, shared) = super::this_element(this)?;
    let raw = {
        let doc = shared.doc()?;
        if !doc.is_element(id, "iframe") {
            return Err(super::illegal());
        }
        doc.element(id)
            .and_then(|el| el.attr(name))
            .map(str::to_owned)
    };
    let value = match raw {
        Some(s) if name == "src" => super::navigation::font_url(&shared, &s).map_or(s, Into::into),
        value => value.unwrap_or_default(),
    };
    Ok(JsString::from(value).into())
}

fn set_iframe_attribute(
    this: &JsValue,
    name: &str,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let (id, shared) = super::this_element(this)?;
    if !shared.doc()?.is_element(id, "iframe") {
        return Err(super::illegal());
    }
    let value = super::node::attribute_value(
        &shared,
        id,
        name,
        args.first().unwrap_or(&JsValue::undefined()),
        ctx,
    )?;
    let (id, shared) = super::this_element(this)?;
    super::node::set_named_attribute(&shared, id, name, &value)?;
    Ok(JsValue::undefined())
}

/// The members of `HTMLIFrameElement.prototype`.
pub(super) fn iframe_members(b: &mut Builder<'_>) {
    super::accessor(
        b,
        "src",
        |this, _, _| iframe_attribute(this, "src"),
        |this, args, ctx| set_iframe_attribute(this, "src", args, ctx),
    );
    super::accessor(
        b,
        "srcdoc",
        |this, _, _| iframe_attribute(this, "srcdoc"),
        |this, args, ctx| set_iframe_attribute(this, "srcdoc", args, ctx),
    );
    getter(b, "contentDocument", |this, _, ctx| {
        let (id, s) = super::this_element(this)?;
        let window = window_of(&s, id)?;
        if window.is_some() {
            names::fill(&s, id, ctx)?;
        }
        let document = names::content_document(&s, window, ctx)?;
        if document.is_null() {
            return blank::document(&s, id, ctx);
        }
        Ok(document)
    });
    getter(b, "contentWindow", |this, _, ctx| {
        let (id, s) = super::this_element(this)?;
        content_window(&s, id, ctx)
    });
}

/// Whether `node` is in the document, in a shadow tree of it too.
fn connected(s: &Shared, node: NodeId) -> JsResult<bool> {
    let d = s.doc()?;
    Ok(d.contains(node) && super::node::relation::composed_root(&d, node) == d.root())
}

/// The id of the window of the frame `iframe`, if that is in the document.
fn window_of(s: &Shared, iframe: NodeId) -> JsResult<Option<WindowId>> {
    if !connected(s, iframe)? {
        return Ok(None);
    }
    Ok(host_of(s).and_then(|host| host.content_window(iframe)))
}

/// The window of the frame `iframe`, or `null` for one that is not in the document.
pub(super) fn content_window(s: &Shared, iframe: NodeId, ctx: &mut Context) -> JsResult<JsValue> {
    match window_of(s, iframe)? {
        Some(window) => window_value(s, window, ctx),
        None => Ok(JsValue::null()),
    }
}

/// The `data`, `origin`, `source`, `lastEventId` and `ports` of a `message` event.
pub(super) fn message_members(
    s: &Shared,
    event: &JsObject,
    init: &MessageEventInit,
    ctx: &mut Context,
) -> JsResult<()> {
    let transferred = super::channels::receive(s, init.data.ports(), ctx)?;
    let data = init.data.0.read_with_ports(ctx, &transferred)?;
    event.create_data_property_or_throw(js_string!("data"), data, ctx)?;
    event.create_data_property_or_throw(
        js_string!("origin"),
        JsString::from(init.origin.as_str()),
        ctx,
    )?;
    let source = match init.source {
        Some(id) => window_value(s, id, ctx)?,
        None => JsValue::null(),
    };
    event.create_data_property_or_throw(js_string!("source"), source, ctx)?;
    event.create_data_property_or_throw(js_string!("lastEventId"), js_string!(""), ctx)?;
    let ports = boa_engine::object::builtins::JsArray::from_iter(
        transferred.into_iter().map(JsValue::from),
        ctx,
    );
    ports.set_integrity_level(IntegrityLevel::Frozen, ctx)?;
    event.create_data_property_or_throw(js_string!("ports"), ports, ctx)?;
    Ok(())
}

impl crate::JsCtx<'_> {
    /// Makes this context the one whose document its window (`host`'s own) shows, for the other
    /// contexts of its [`Agent`](crate::Agent): they reach its global object from now on, until
    /// [`WindowsHost::is_current`] says that the window shows another. Called before the document
    /// is attached; nothing for a context without an agent.
    pub fn join_windows(&mut self, host: Rc<dyn WindowsHost>) -> Result<(), crate::JsError> {
        names::join(&mut self.ctx, host).map_err(crate::convert_error)
    }

    /// Gives the context its view of the other windows: `parent`, `top`, `frames`, `length`,
    /// `postMessage` and `HTMLIFrameElement.contentWindow` (see [`WindowsHost`]).
    pub fn attach_windows(&mut self, host: Rc<dyn WindowsHost>) -> Result<(), crate::JsError> {
        let shared = self
            .dom
            .as_ref()
            .ok_or_else(|| crate::JsError::Thrown("no document".into()))?
            .clone();
        if shared.windows.borrow().host.is_some() {
            return Err(crate::JsError::Thrown("windows already attached".into()));
        }
        install(&mut self.ctx).map_err(crate::convert_error)?;
        shared.windows.borrow_mut().host = Some(host);
        names::installed(&mut self.ctx).map_err(crate::convert_error)
    }
}

impl Message {
    /// The data as text for another process. The host carries the ports and the route.
    pub fn to_remote(&self) -> Option<String> {
        self.0.to_remote()
    }
    /// The message that `text` holds, with the ports that the host has made for it.
    pub fn from_remote(text: &str, ports: Vec<u64>) -> Option<Self> {
        Some(Self::with_ports(
            HistoryState::from_remote(text, ports.len())?,
            ports,
        ))
    }
}
