//! What script has of a window of another origin: HTML's `WindowProxy` and `Location` where a
//! caller of another origin asks.
//!
//! The window has `window`, `self`, `frames`, `location`, `close`, `closed`, `focus`, `blur`,
//! `length`, `top`, `opener`, `parent` and `postMessage`, and its frames by index and by name (a
//! consent script finds the window that answers it by the name of a frame there). Its location can
//! be set and has `replace`. Everything else throws `SecurityError`, which is how a script finds
//! out whose window it has. `close`, `focus` and `blur` do nothing.
//!
//! Setting the location navigates the frame of an `iframe` of this document, the page or the
//! parent, and no other window.
//!
//! A window that is closed, that has loaded nothing or that is of this document's own origin is a
//! stub too where the two share no engine. There a member that is missing here is `undefined`: the
//! error would say that the origin is another. Its location can be read (strings, no object of the
//! other context), and one that has loaded nothing has a `document` (see [`super::blank`]).
//!
//! Each is a proxy of an object with a `null` prototype that has the members, all configurable; the
//! traps decide what is seen of them and add the frames.

use std::{ops::Range, rc::Rc};

use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsSymbol, JsValue, NativeFunction, js_string,
    object::builtins::{JsArray, JsFunction},
    property::{PropertyDescriptor, PropertyKey},
    traps::{Answer, HostTraps, Target},
};
use boa_gc::{Finalize, Trace};
use url::{Position, Url};

use super::{WindowId, blank, connected, events, host_of, post_message, window_value};
use crate::dom::{
    Shared, collections::reflect_describe, illegal, navigation::Other, windows::WindowsHost,
};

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
            .ok_or_else(|| crate::dom::type_error("a URL is required"))?;
        let other = host_of(&s).and_then(|h| match h.frame_of(id) {
            Some(iframe) => Some(Other::Frame(iframe)),
            None if id == h.top() => Some(Other::Top),
            None => (h.parent_of(h.own()) == Some(id)).then_some(Other::Parent),
        });
        crate::dom::navigation::navigate_other(&s, other, url, ctx)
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Window,
    Location,
}

/// The traps are properties of the handler.
struct Traps;

impl HostTraps for Traps {
    fn get(&self, _: &Target, _: &PropertyKey, _: &mut Context) -> JsResult<Answer> {
        Ok(Answer::Trap)
    }
}

/// What a stub has under a name.
enum Member {
    /// What its target has.
    Own,
    /// The window of a frame.
    Frame(JsValue),
    /// The document of a frame that has loaded nothing.
    Document(JsValue),
    /// `href` of a location that can only be set.
    WriteOnly,
    /// Nothing, and that may be known.
    Missing,
}

fn denied(s: &Shared) -> boa_engine::JsError {
    s.exc("SecurityError", "Blocked access to a cross-origin window")
}

/// Whether the frame of the window `id` is gone. The host hears of one that was taken out only
/// after the script.
fn closed(s: &Shared, host: &dyn WindowsHost, id: WindowId) -> JsResult<bool> {
    let taken_out = match host.frame_of(id) {
        Some(iframe) => !connected(s, iframe)?,
        None => false,
    };
    Ok(taken_out || host.closed(id))
}

/// Whether script may know that something is missing in the window `id`.
fn open(s: &Shared, host: &dyn WindowsHost, id: WindowId) -> JsResult<bool> {
    Ok(host.url_of(id).is_some() || closed(s, host, id)?)
}

impl Kind {
    fn member(
        self,
        s: &Shared,
        id: WindowId,
        target: &JsObject,
        key: &PropertyKey,
        ctx: &mut Context,
    ) -> JsResult<Member> {
        let host = host_of(s).ok_or_else(|| denied(s))?;
        let own = target.has_own_property(key.clone(), ctx)?;
        if self == Self::Location {
            let name = |name| *key == PropertyKey::from(name);
            return match host.url_of(id) {
                Some(_) if own => Ok(Member::Own),
                Some(_) => Ok(Member::Missing),
                None if name(js_string!("href")) => Ok(Member::WriteOnly),
                None if name(js_string!("replace")) || (own && is_quiet(key)) => Ok(Member::Own),
                None => Err(denied(s)),
            };
        }
        if own {
            return Ok(Member::Own);
        }
        let frame = match key {
            PropertyKey::Index(i) => host.children_of(id).into_iter().nth(i.get() as usize),
            PropertyKey::String(name) if !name.is_empty() => {
                let children = host.children_of(id).into_iter();
                children
                    .into_iter()
                    .find(|(_, frame)| name == frame.as_str())
            }
            _ => None,
        };
        if let Some((frame, _)) = frame {
            return window_value(s, frame, ctx).map(Member::Frame);
        }
        let document = match host.frame_of(id) {
            Some(iframe) => blank::document(s, iframe, ctx)?,
            None => JsValue::null(),
        };
        if !document.is_null() && *key == PropertyKey::from(js_string!("document")) {
            return Ok(Member::Document(document));
        }
        if !document.is_null() || open(s, &*host, id)? {
            return Ok(Member::Missing);
        }
        Err(denied(s))
    }
}

/// The names that promises and the operators of the language ask any object for: they are there,
/// and `undefined`.
fn quiet() -> [PropertyKey; 4] {
    [
        js_string!("then").into(),
        JsSymbol::to_string_tag().into(),
        JsSymbol::has_instance().into(),
        JsSymbol::is_concat_spreadable().into(),
    ]
}

fn is_quiet(key: &PropertyKey) -> bool {
    quiet().contains(key)
}

/// The descriptor of a property that cannot be written.
fn fixed(value: impl Into<JsValue>, enumerable: bool, ctx: &mut Context) -> JsResult<JsValue> {
    let out = JsObject::with_null_proto();
    out.create_data_property_or_throw(js_string!("value"), value.into(), ctx)?;
    out.create_data_property_or_throw(js_string!("writable"), false, ctx)?;
    out.create_data_property_or_throw(js_string!("enumerable"), enumerable, ctx)?;
    out.create_data_property_or_throw(js_string!("configurable"), true, ctx)?;
    Ok(out.into())
}

/// A trap of the stub of the window `id`: gets the target, the key and what comes after those.
type Trap = fn(Asked<'_>, &mut Context) -> JsResult<JsValue>;

struct Asked<'a> {
    kind: Kind,
    id: WindowId,
    s: Rc<Shared>,
    args: &'a [JsValue],
}

impl Asked<'_> {
    fn target(&self) -> JsResult<JsObject> {
        let target = self.args.first().and_then(JsValue::as_object);
        target.ok_or_else(illegal)
    }

    fn key(&self, ctx: &mut Context) -> JsResult<PropertyKey> {
        self.args.get(1).ok_or_else(illegal)?.to_property_key(ctx)
    }

    fn member(&self, ctx: &mut Context) -> JsResult<Member> {
        let key = self.key(ctx)?;
        let target = self.target()?;
        self.kind.member(&self.s, self.id, &target, &key, ctx)
    }
}

fn get(asked: Asked<'_>, ctx: &mut Context) -> JsResult<JsValue> {
    match asked.member(ctx)? {
        Member::Own => {
            let key = asked.key(ctx)?;
            asked.target()?.get(key, ctx)
        }
        Member::Frame(value) | Member::Document(value) => Ok(value),
        Member::WriteOnly => Err(denied(&asked.s)),
        Member::Missing => Ok(JsValue::undefined()),
    }
}

fn has(asked: Asked<'_>, ctx: &mut Context) -> JsResult<JsValue> {
    Ok((!matches!(asked.member(ctx)?, Member::Missing)).into())
}

fn describe(asked: Asked<'_>, ctx: &mut Context) -> JsResult<JsValue> {
    match asked.member(ctx)? {
        Member::Own => reflect_describe(&asked.args[..2], ctx),
        Member::WriteOnly => {
            let out = reflect_describe(&asked.args[..2], ctx)?;
            let object = out.as_object().ok_or_else(illegal)?;
            object.create_data_property_or_throw(js_string!("get"), JsValue::undefined(), ctx)?;
            Ok(out)
        }
        Member::Frame(value) | Member::Document(value) => fixed(value, true, ctx),
        Member::Missing => Ok(JsValue::undefined()),
    }
}

fn set(asked: Asked<'_>, ctx: &mut Context) -> JsResult<JsValue> {
    let key = asked.key(ctx)?;
    let settable = match asked.kind {
        Kind::Window => js_string!("location"),
        Kind::Location => js_string!("href"),
    };
    if key == PropertyKey::from(settable) {
        let value = asked.args.get(2).cloned().unwrap_or_default();
        return Ok(asked.target()?.set(key, value, false, ctx)?.into());
    }
    refuse(asked, ctx)
}

/// Writes, definitions and deletions: an error that says so, or nothing done.
fn refuse(asked: Asked<'_>, _: &mut Context) -> JsResult<JsValue> {
    let host = host_of(&asked.s).ok_or_else(|| denied(&asked.s))?;
    match open(&asked.s, &*host, asked.id)? {
        true => Ok(false.into()),
        false => Err(denied(&asked.s)),
    }
}

fn keys(asked: Asked<'_>, ctx: &mut Context) -> JsResult<JsValue> {
    let host = host_of(&asked.s).ok_or_else(|| denied(&asked.s))?;
    let mut keys = asked.target()?.own_property_keys(ctx)?;
    if asked.kind == Kind::Window {
        let frames = 0..host.children_of(asked.id).len() as u32;
        keys.splice(0..0, frames.map(PropertyKey::from));
    } else if host.url_of(asked.id).is_none() {
        let href = [js_string!("href"), js_string!("replace")].map(PropertyKey::from);
        keys.retain(|key| href.contains(key) || is_quiet(key));
    }
    let keys = JsArray::from_iter(keys.into_iter().map(JsValue::from), ctx);
    keys.set_prototype_of(None, ctx)?;
    Ok(keys.into())
}

/// The prototype stays `null`.
fn set_prototype(asked: Asked<'_>, _: &mut Context) -> JsResult<JsValue> {
    Ok(asked.args.get(1).is_some_and(JsValue::is_null).into())
}

fn refuse_quietly(_: Asked<'_>, _: &mut Context) -> JsResult<JsValue> {
    Ok(false.into())
}

/// The object that script gets, with `members` that are functions or accessors.
/// The native data of a stub's target, so that trusted code can tell a window stub from any
/// other host proxy.
#[derive(JsData, Trace, Finalize)]
pub(super) struct WindowStub;

/// Whether `object` is a cross-origin window stub.
pub(super) fn is_window(object: &JsObject, ctx: &mut Context) -> bool {
    ctx.host_target(object)
        .is_some_and(|target| target.downcast_ref::<WindowStub>().is_some())
}

fn made(
    kind: Kind,
    id: WindowId,
    members: Vec<(&'static str, PropertyDescriptor)>,
    ctx: &mut Context,
) -> JsResult<JsObject> {
    let target = JsObject::from_proto_and_data(None::<JsObject>, WindowStub);
    for (name, member) in members {
        target.define_property_or_throw(JsString::from(name), member, ctx)?;
    }
    for key in quiet() {
        let nothing = PropertyDescriptor::builder().value(JsValue::undefined());
        let nothing = nothing.writable(false).enumerable(false).configurable(true);
        target.define_property_or_throw(key, nothing, ctx)?;
    }
    let traps: [(&str, Trap); 9] = [
        ("get", get),
        ("has", has),
        ("getOwnPropertyDescriptor", describe),
        ("set", set),
        ("defineProperty", refuse),
        ("deleteProperty", refuse),
        ("ownKeys", keys),
        ("setPrototypeOf", set_prototype),
        ("preventExtensions", refuse_quietly),
    ];
    let handler = ctx.host_handler(Rc::new(Traps))?;
    for (name, trap) in traps {
        let trap = NativeFunction::from_copy_closure(move |_, args, ctx| {
            let s = events::shared_of(ctx)?;
            trap(Asked { kind, id, s, args }, ctx)
        });
        let trap = trap.to_js_function(ctx.realm());
        handler.create_data_property_or_throw(JsString::from(name), trap, ctx)?;
    }
    ctx.host_proxy(&target, &handler)
}

fn accessor(get: Option<JsFunction>, set: Option<JsFunction>) -> PropertyDescriptor {
    let made = PropertyDescriptor::builder();
    let made = made.enumerable(false).configurable(true);
    made.maybe_get(get).maybe_set(set).build()
}

fn method(f: NativeFunction, ctx: &mut Context) -> PropertyDescriptor {
    let made = PropertyDescriptor::builder().value(f.to_js_function(ctx.realm()));
    let made = made.writable(false).enumerable(false).configurable(true);
    made.build()
}

/// The `location` of the window `id`: a same-origin one can be read, every one can be set.
fn location(id: WindowId, ctx: &mut Context) -> JsResult<JsObject> {
    let url = move |ctx: &mut Context| -> JsResult<Url> {
        let s = events::shared_of(ctx)?;
        host_of(&s)
            .and_then(|h| h.url_of(id))
            .ok_or_else(|| denied(&s))
    };
    let read = move || {
        NativeFunction::from_copy_closure(move |_, _, ctx| {
            Ok(JsString::from(url(ctx)?.as_str()).into())
        })
    };
    let href = accessor(
        Some(read().to_js_function(ctx.realm())),
        Some(navigator(id).to_js_function(ctx.realm())),
    );
    let mut members = vec![
        ("href", href),
        ("replace", method(navigator(id), ctx)),
        ("assign", method(navigator(id), ctx)),
        ("toString", method(read(), ctx)),
    ];
    for (name, range) in URL_PARTS {
        let (from, to) = (range.start, range.end);
        let part = NativeFunction::from_copy_closure(move |_, _, ctx| {
            let url = url(ctx)?;
            Ok(match name {
                "origin" => JsString::from(url.origin().ascii_serialization()),
                // The scheme with its colon, without the slashes after it.
                "protocol" => JsString::from(format!("{}:", url.scheme())),
                // An empty query or fragment has no `?` or `#` here.
                "search" | "hash" if url[from..to].len() == 1 => JsString::default(),
                _ => JsString::from(&url[from..to]),
            }
            .into())
        });
        let part = part.to_js_function(ctx.realm());
        members.push((name, accessor(Some(part), None)));
    }
    made(Kind::Location, id, members, ctx)
}

/// The stub for the window `id`.
pub(super) fn window(id: WindowId, ctx: &mut Context) -> JsResult<JsObject> {
    let post = NativeFunction::from_copy_closure(move |_, args, ctx| post_message(id, args, ctx));
    let nothing = || NativeFunction::from_copy_closure(|_, _, _| Ok(JsValue::undefined()));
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
    let opener = stub_getter(ctx, id, |_, _, _| Ok(JsValue::null()));
    let length = stub_getter(ctx, id, |s, id, _| {
        Ok(host_of(s).map_or(0, |h| h.children_of(id).len()).into())
    });
    let closed = stub_getter(ctx, id, |s, id, _| {
        let Some(host) = host_of(s) else {
            return Ok(true.into());
        };
        closed(s, &*host, id).map(Into::into)
    });
    let location = location(id, ctx)?;
    let set_location = navigator(id).to_js_function(ctx.realm());
    let get_location = NativeFunction::from_copy_closure_with_captures(
        |_, _, l, _| Ok(l.clone().into()),
        location,
    )
    .to_js_function(ctx.realm());
    let members = vec![
        ("window", accessor(Some(this.clone()), None)),
        ("self", accessor(Some(this.clone()), None)),
        ("location", accessor(Some(get_location), Some(set_location))),
        ("close", method(nothing(), ctx)),
        ("closed", accessor(Some(closed), None)),
        ("focus", method(nothing(), ctx)),
        ("blur", method(nothing(), ctx)),
        ("frames", accessor(Some(this), None)),
        ("length", accessor(Some(length), None)),
        ("top", accessor(Some(top), None)),
        ("opener", accessor(Some(opener), None)),
        ("parent", accessor(Some(parent), None)),
        ("postMessage", method(post, ctx)),
    ];
    made(Kind::Window, id, members, ctx)
}
