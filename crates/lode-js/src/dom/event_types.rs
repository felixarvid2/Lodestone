//! The event interfaces: `Event`, `CustomEvent`, `UIEvent`, `MouseEvent`, `PointerEvent`,
//! `WheelEvent`, `KeyboardEvent`, `FocusEvent`, `InputEvent` and `TransitionEvent` (DOM Standard
//! §2.2; UI Events; Clipboard and Input Events; CSS Transitions 1 §6.1).
//!
//! One native type, [`EventData`], backs every event object; its [`Kind`] says which interface
//! the object is an instance of, so a getter of `MouseEvent.prototype` on a plain `Event` throws
//! `Illegal invocation`. Constructors read their dictionary as WebIDL says (members in
//! alphabetical order, parent dictionaries first) and honour `new.target`, so `class X extends
//! Event` works. The members implemented are the basic ones; the full key table of
//! `KeyboardEvent` and coalesced pointer events are not included.
//!
//! The host creates trusted events with [`HostEvent`] ([`crate::JsContext::dispatch_event`]).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::object::ConstructorBuilder;
use boa_engine::property::Attribute;
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsValue, NativeFunction, js_string,
};
use boa_gc::{Finalize, GcRefCell, Trace};
use lode_dom::NodeId;

use super::events::{self, shared_of, target_of};
use super::{Native, Shared, getter, illegal, type_error, wrap};

/// Which interface an event object is an instance of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Kind {
    #[default]
    Event,
    Custom,
    Error,
    Ui,
    Mouse,
    Pointer,
    Wheel,
    Keyboard,
    Focus,
    Input,
    Text,
    Transition,
    Animation,
}

impl Kind {
    /// `UIEvent` or one of its subinterfaces.
    fn is_ui(self) -> bool {
        matches!(
            self,
            Kind::Ui
                | Kind::Mouse
                | Kind::Pointer
                | Kind::Wheel
                | Kind::Keyboard
                | Kind::Focus
                | Kind::Input
                | Kind::Text
        )
    }

    fn is_mouse(self) -> bool {
        matches!(self, Kind::Mouse | Kind::Pointer | Kind::Wheel)
    }
    fn has_modifiers(self) -> bool {
        self.is_mouse() || self == Kind::Keyboard
    }
}

/// The plain-data state of an event.
#[derive(Clone, Debug, Default)]
pub(super) struct EvState {
    pub kind: Kind,
    pub ty: String,
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
    /// The canceled flag (`defaultPrevented`).
    pub canceled: bool,
    pub stop: bool,
    pub stop_imm: bool,
    pub in_passive: bool,
    pub dispatching: bool,
    /// Made by `createEvent()` and not initialized: it cannot be dispatched yet.
    pub uninitialized: bool,
    pub trusted: bool,
    /// A script's click that its activation behaviour is dispatching (`layers.js`).
    pub activating: bool,
    /// `eventPhase`: 0 none, 1 capturing, 2 at target, 3 bubbling.
    pub phase: u8,
    pub time: f64,
    // ErrorEvent (the traced error uses the same slot as CustomEvent.detail).
    pub error_message: String,
    pub filename: String,
    pub lineno: u32,
    pub colno: u32,
    // UIEvent
    pub detail: i32,
    pub view_window: bool,
    // MouseEvent
    pub screen_x: f64,
    pub screen_y: f64,
    pub movement: (f64, f64),
    pub client_x: f64,
    pub client_y: f64,
    pub button: i16,
    pub buttons: u16,
    pub page_x: f64,
    pub page_y: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    // PointerEvent and WheelEvent
    pub height: f64,
    pub is_primary: bool,
    pub pointer_id: i32,
    pub pointer_type: String,
    pub pressure: f64,
    pub tangential_pressure: f64,
    pub tilt_x: i32,
    pub tilt_y: i32,
    /// The altitude and the azimuth that script gave a pointer event, else from the tilt.
    pub angles: (Option<f64>, Option<f64>),
    pub twist: u32,
    pub width: f64,
    pub delta_mode: u32,
    pub delta_x: f64,
    pub delta_y: f64,
    pub delta_z: f64,
    // MouseEvent and KeyboardEvent
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    // KeyboardEvent
    pub key: String,
    pub code: String,
    pub location: u32,
    pub repeat: bool,
    pub composing: bool,
    pub key_code: u32,
    pub char_code: u32,
    // InputEvent
    pub data: Option<String>,
    pub input_type: String,
    // TextEvent
    pub text_data: String,
    // TransitionEvent
    pub property_name: String,
    pub elapsed_time: f64,
    pub pseudo_element: String,
}

/// The native data of every event object.
#[derive(Trace, JsData)]
pub(super) struct EventData {
    #[unsafe_ignore_trace]
    pub st: RefCell<EvState>,
    pub target: GcRefCell<Option<JsObject>>,
    pub current: GcRefCell<Option<JsObject>>,
    /// `relatedTarget` of `MouseEvent` and `FocusEvent`.
    pub related: GcRefCell<Option<JsObject>>,
    /// `CustomEvent.detail`.
    pub detail: GcRefCell<JsValue>,
    /// For an event of [`RECORDS`]: which one, and the values of its members.
    #[unsafe_ignore_trace]
    record: Cell<Option<usize>>,
    values: GcRefCell<Vec<JsValue>>,
}

impl Finalize for EventData {}

impl EventData {
    fn new(st: EvState) -> Self {
        Self {
            st: RefCell::new(st),
            target: GcRefCell::new(None),
            current: GcRefCell::new(None),
            related: GcRefCell::new(None),
            detail: GcRefCell::new(JsValue::null()),
            record: Cell::new(None),
            values: GcRefCell::new(Vec::new()),
        }
    }

    fn keep(&self, record: usize, values: Vec<JsValue>) {
        self.record.set(Some(record));
        *self.values.borrow_mut() = values;
    }

    /// `preventDefault()`: sets the canceled flag if the event is cancelable and not in a passive
    /// listener.
    pub(super) fn cancel(&self) {
        let mut st = self.st.borrow_mut();
        if st.cancelable && !st.in_passive {
            st.canceled = true;
        }
    }

    /// The end of a dispatch (also an aborted one): clears what the standard clears.
    pub(super) fn finish_dispatch(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.dispatching = false;
            st.phase = 0;
            st.stop = false;
            st.stop_imm = false;
            st.in_passive = false;
        }
        *self.current.borrow_mut() = None;
    }
}

/// The prototypes of the event interfaces.
pub(super) struct EventProtos {
    /// `EventTarget.prototype.dispatchEvent`, whatever the page does to that.
    pub dispatch: JsObject,
    pub event: JsObject,
    pub custom: JsObject,
    pub error: JsObject,
    pub ui: JsObject,
    pub mouse: JsObject,
    pub pointer: JsObject,
    pub wheel: JsObject,
    pub keyboard: JsObject,
    pub focus: JsObject,
    pub input: JsObject,
    pub text: JsObject,
    pub transition: JsObject,
    pub animation: JsObject,
    /// The interfaces of [`RECORDS`], by the type of the trusted events made with them.
    pub records: HashMap<&'static str, JsObject>,
}

/// How a member of an event interface in [`RECORDS`] is converted, with its default.
#[derive(Clone, Copy)]
enum Member {
    /// `any` or a nullable interface: `null`.
    Any,
    /// `DOMString?`: `null`.
    Nullable,
    Text,
    Bool,
    Number,
}

/// An event interface that only adds members to `Event`: the interface, the type of the trusted
/// events the host makes with it (or `""`) and its dictionary, in WebIDL order. The event keeps
/// their values in that order ([`EventData::record`]) for the getters of the interface.
type Record = (
    &'static str,
    &'static str,
    &'static [(&'static str, Member)],
);
const RECORDS: &[Record] = &[
    (
        "PopStateEvent",
        "popstate",
        &[
            ("hasUAVisualTransition", Member::Bool),
            ("state", Member::Any),
        ],
    ),
    (
        "HashChangeEvent",
        "hashchange",
        &[("newURL", Member::Text), ("oldURL", Member::Text)],
    ),
    (
        "PageTransitionEvent",
        "pageshow",
        &[("persisted", Member::Bool)],
    ),
    (
        "StorageEvent",
        "storage",
        &[
            ("key", Member::Nullable),
            ("newValue", Member::Nullable),
            ("oldValue", Member::Nullable),
            ("storageArea", Member::Any),
            ("url", Member::Text),
        ],
    ),
    (
        "CloseEvent",
        "",
        &[
            ("code", Member::Number),
            ("reason", Member::Text),
            ("wasClean", Member::Bool),
        ],
    ),
    ("TrackEvent", "", &[("track", Member::Any)]),
    ("SubmitEvent", "submit", &[("submitter", Member::Any)]),
];

/// The getters of the interface `RECORDS[index]`.
fn record_members(b: &mut ConstructorBuilder<'_>, index: usize) {
    for (i, (name, _)) in RECORDS[index].2.iter().enumerate() {
        let get = NativeFunction::from_copy_closure(move |this, _, _| {
            with_event(this, |e| {
                let values = e.values.borrow();
                let value = values.get(i).filter(|_| e.record.get() == Some(index));
                value.cloned().ok_or_else(illegal)
            })?
        });
        let get = super::half(b.context(), get, "get", name);
        let flags = Attribute::CONFIGURABLE | Attribute::ENUMERABLE;
        b.accessor(JsString::from(*name), Some(get), None, flags);
    }
}

/// `new PopStateEvent(type, init)` and the other interfaces of [`RECORDS`].
fn construct_record(
    index: usize,
    new_target: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let (iface, _, members) = RECORDS[index];
    let event = construct(Kind::Event, iface, new_target, args, ctx)?;
    let init = dict_arg(args, 1, iface)?;
    let mut values = Vec::with_capacity(members.len());
    for &(name, kind) in members {
        let given = member(&init, name, ctx)?;
        let value = match (kind, given) {
            (Member::Any, v) => v.unwrap_or_else(JsValue::null),
            (Member::Nullable, None) => JsValue::null(),
            (Member::Nullable, Some(v)) if v.is_null() => v,
            (Member::Nullable | Member::Text, Some(v)) => v.to_string(ctx)?.into(),
            (Member::Text, None) => js_string!("").into(),
            (Member::Bool, v) => v.is_some_and(|v| v.to_boolean()).into(),
            (Member::Number, v) => v.map_or(Ok(0), |v| v.to_u32(ctx))?.into(),
        };
        values.push(value);
    }
    with_event(&event, |e| e.keep(index, values))?;
    Ok(event)
}

impl EventProtos {
    fn of(&self, k: Kind) -> &JsObject {
        match k {
            Kind::Event => &self.event,
            Kind::Custom => &self.custom,
            Kind::Error => &self.error,
            Kind::Ui => &self.ui,
            Kind::Mouse => &self.mouse,
            Kind::Pointer => &self.pointer,
            Kind::Wheel => &self.wheel,
            Kind::Keyboard => &self.keyboard,
            Kind::Focus => &self.focus,
            Kind::Input => &self.input,
            Kind::Text => &self.text,
            Kind::Transition => &self.transition,
            Kind::Animation => &self.animation,
        }
    }
}

// ---- the host's description of a trusted event ----

/// Which interface a trusted event is created as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HostEventKind {
    /// A plain `Event` (`submit`, `reset`, `load`, `DOMContentLoaded`).
    #[default]
    Event,
    /// An uncaught exception at window.
    Error,
    /// A `MouseEvent` (`click`, `mousedown`, `mouseup`, `mousemove`).
    Mouse,
    Pointer,
    Wheel,
    /// A `KeyboardEvent` (`keydown`, `keyup`).
    Keyboard,
    Input,
    /// A `FocusEvent` (`focus`, `blur`).
    Focus,
}

/// A trusted event the host dispatches ([`crate::JsContext::dispatch_event`]): plain data, no
/// engine handle. Members that do not belong to the `kind` are ignored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostEvent {
    pub touch_pointer: Option<(i32, bool)>,
    pub contacts: Option<(Vec<super::TouchPoint>, super::TouchPoint)>,
    pub kind: HostEventKind,
    /// The event type, for example `"click"`.
    pub type_: String,
    pub bubbles: bool,
    pub cancelable: bool,
    /// `UIEvent.detail` (the click count for mouse events).
    pub detail: i32,
    pub movement: (f64, f64),
    pub client_x: f64,
    pub client_y: f64,
    pub screen_x: f64,
    pub screen_y: f64,
    pub button: i16,
    pub buttons: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    /// Scroll position of the receiving document and the hit point in the target box.
    pub scroll: (f64, f64),
    pub offset: Option<(f64, f64)>,
    /// Wheel displacement in CSS pixels.
    pub delta: (f64, f64),
    pub composing: bool,
    pub input: Option<(String, Option<String>)>,
    /// `KeyboardEvent.key`, `code`, `location` and `repeat`.
    pub key: String,
    pub code: String,
    pub location: u32,
    pub repeat: bool,
    /// `relatedTarget` of a mouse or focus event.
    pub related: Option<NodeId>,
    /// A submit button when requestSubmit dispatched this event.
    pub submitter: Option<NodeId>,
    /// The two document URLs for a hashchange event.
    pub hash_urls: Option<(String, String)>,
    /// What a `message` event carries (`data`, `origin`, `source`).
    pub message: Option<super::windows::MessageEventInit>,
    /// What a `storage` event tells.
    pub storage: Option<std::rc::Rc<super::storage::StorageNews>>,
    /// A transition event's `propertyName` and `elapsedTime` (seconds): the event is a
    /// `TransitionEvent` (whatever `kind` says).
    pub transition: Option<(String, f64)>,
    /// Animation name and elapsed seconds for an AnimationEvent.
    pub animation: Option<(String, f64)>,
    /// A transition event's `pseudoElement` (`::before`, ...; empty for the element itself).
    pub pseudo_element: String,
}

impl HostEvent {
    /// A plain event of `type_`.
    pub fn new(type_: &str, bubbles: bool, cancelable: bool) -> Self {
        Self {
            type_: type_.to_owned(),
            bubbles,
            cancelable,
            ..Self::default()
        }
    }
}

/// Makes the event object `event` one of the browser's.
pub(super) fn trust(event: &JsValue) -> JsResult<()> {
    let object = event.as_object().ok_or_else(illegal)?;
    let data = object.downcast_ref::<EventData>().ok_or_else(illegal)?;
    data.st.borrow_mut().trusted = true;
    Ok(())
}

/// Builds the event object of a [`HostEvent`] (trusted).
pub(super) fn create_host_event(
    shared: &Rc<Shared>,
    ctx: &mut Context,
    h: &HostEvent,
) -> JsResult<JsObject> {
    let kind = match h.kind {
        HostEventKind::Event if h.contacts.is_some() => Kind::Ui,
        HostEventKind::Event => Kind::Event,
        HostEventKind::Error => Kind::Error,
        HostEventKind::Mouse => Kind::Mouse,
        HostEventKind::Pointer => Kind::Pointer,
        HostEventKind::Wheel => Kind::Wheel,
        HostEventKind::Keyboard => Kind::Keyboard,
        HostEventKind::Focus => Kind::Focus,
        HostEventKind::Input => Kind::Input,
    };
    let kind = if h.animation.is_some() {
        Kind::Animation
    } else if h.transition.is_some() {
        Kind::Transition
    } else {
        kind
    };
    let related = match h.related {
        Some(id) if kind.is_mouse() || kind == Kind::Focus => wrap(shared, id)?.as_object(),
        _ => None,
    };
    let mut st = EvState {
        kind,
        ty: h.type_.clone(),
        bubbles: h.bubbles,
        cancelable: h.cancelable,
        trusted: true,
        time: shared.events.clock().stamp(),
        ..EvState::default()
    };
    if kind.is_ui() {
        st.detail = h.detail;
        st.composed = true;
        st.view_window = true;
    }
    if kind.is_mouse() {
        st.page_x = h.client_x + h.scroll.0;
        st.page_y = h.client_y + h.scroll.1;
        (st.offset_x, st.offset_y) = h.offset.unwrap_or((h.client_x, h.client_y));
        if kind == Kind::Pointer {
            (st.pointer_id, st.is_primary) = h.touch_pointer.unwrap_or((1, true));
            st.pointer_type = if h.touch_pointer.is_some() {
                "touch"
            } else {
                "mouse"
            }
            .into();
            st.width = 1.0;
            st.height = 1.0;
            st.pressure = if h.buttons == 0 { 0.0 } else { 0.5 };
        } else if kind == Kind::Wheel {
            (st.delta_x, st.delta_y) = h.delta;
        }
        st.movement = h.movement;
        st.client_x = h.client_x;
        st.client_y = h.client_y;
        st.screen_x = h.screen_x;
        st.screen_y = h.screen_y;
        st.button = h.button;
        st.buttons = h.buttons;
    }
    if kind.has_modifiers() {
        st.ctrl = h.ctrl;
        st.shift = h.shift;
        st.alt = h.alt;
        st.meta = h.meta;
    }
    if let Some((name, elapsed)) = h.animation.as_ref().or(h.transition.as_ref()) {
        st.property_name = name.clone();
        st.elapsed_time = *elapsed;
        st.pseudo_element.clone_from(&h.pseudo_element);
    }
    if kind == Kind::Keyboard {
        let k = h.key.as_str();
        let code = match k {
            "Enter" => 13,
            "Backspace" => 8,
            "Delete" => 46,
            "Tab" => 9,
            "Escape" => 27,
            "PageUp" => 33,
            "PageDown" => 34,
            "End" => 35,
            "Home" => 36,
            "ArrowLeft" => 37,
            "ArrowUp" => 38,
            "ArrowRight" => 39,
            "ArrowDown" => 40,
            _ if k.chars().count() == 1 => k.chars().next().unwrap_or_default() as u32,
            _ => 0,
        };
        if h.type_ == "keypress" {
            st.char_code = code;
            st.key_code = code
        } else {
            st.key_code = if h.composing {
                229
            } else if h.location == 3 && (48..=57).contains(&code) {
                code + 48
            } else if (97..=122).contains(&code) {
                code - 32
            } else {
                code
            }
        }
        st.key = h.key.clone();
        st.code = h.code.clone();
        st.location = h.location;
        st.repeat = h.repeat;
        st.composing = h.composing;
    }
    if let Some((kind, data)) = &h.input {
        st.input_type = kind.clone();
        st.data = data.clone();
        st.composing = h.composing
    }
    let mut error = JsValue::null();
    if kind == Kind::Error
        && let Some(info) = ctx.get_data::<Thrown>()
    {
        st.error_message = info.message.clone();
        st.filename = info.filename.clone();
        st.lineno = info.line;
        st.colno = info.column;
        error = info.value.clone();
    }
    let data = EventData::new(st);
    *data.detail.borrow_mut() = error;
    *data.related.borrow_mut() = related;
    let protos = &shared.protos.events;
    let proto = match h.type_.as_str() {
        // Both are `PageTransitionEvent`.
        "pagehide" => protos.records.get("pageshow"),
        ty if kind == Kind::Event => protos.records.get(ty),
        _ => None,
    };
    let proto = proto.unwrap_or_else(|| protos.of(kind)).clone();
    let obj = JsObject::from_proto_and_data(proto, data);
    let ty = if h.type_ == "pagehide" {
        "pageshow"
    } else {
        h.type_.as_str()
    };
    let record = RECORDS
        .iter()
        .position(|r| r.1 == ty && kind == Kind::Event);
    if let Some(record) = record {
        // In the order of the dictionary in `RECORDS`.
        let values = match ty {
            "pageshow" => vec![false.into()],
            "popstate" => vec![false.into(), super::navigation::current_state(ctx)?],
            "hashchange" => {
                let (old, new) = h.hash_urls.clone().unwrap_or_default();
                vec![JsString::from(new).into(), JsString::from(old).into()]
            }
            "storage" => super::storage::event_members(h.storage.as_deref(), ctx)?,
            _ => vec![super::wrap_opt(shared, h.submitter)?],
        };
        with_event(&obj.clone().into(), |e| e.keep(record, values))?;
    }
    if let Some((points, delta)) = &h.contacts {
        super::touch::populate(shared, &obj, points, delta, ctx)?;
    }
    if let Some(init) = &h.message {
        super::windows::message_members(shared, &obj, init, ctx)?;
    }
    Ok(obj)
}

/// The altitude and the azimuth, in radians, of a pen tilted by this many degrees (Pointer Events
/// §8.1).
fn tilt_angles(x: i32, y: i32) -> (f64, f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (x, y) = (f64::from(x).to_radians(), f64::from(y).to_radians());
    let flat = |v: f64| (v.abs() - FRAC_PI_2).abs() < 1e-9;
    let azimuth = match (x == 0.0, y == 0.0) {
        (true, true) => 0.0,
        (true, false) => {
            if y > 0.0 {
                FRAC_PI_2
            } else {
                1.5 * PI
            }
        }
        (false, true) => {
            if x > 0.0 {
                0.0
            } else {
                PI
            }
        }
        // Flat on the surface: the other angle does not say where it points.
        _ if flat(x) || flat(y) => 0.0,
        _ => y.tan().atan2(x.tan()).rem_euclid(2.0 * PI),
    };
    let altitude = if flat(x) || flat(y) {
        0.0
    } else {
        (1.0 / (x.tan().powi(2) + y.tan().powi(2)).sqrt()).atan()
    };
    (altitude, azimuth)
}

/// The tilt in degrees of a pen at this altitude and azimuth (Pointer Events §8.1).
fn angles_tilt(altitude: f64, azimuth: f64) -> (i32, i32) {
    let tilt = |part: f64| part.atan2(altitude.tan()).to_degrees().round() as i32;
    (tilt(azimuth.cos()), tilt(azimuth.sin()))
}

// ---- receivers ----

fn with_event<R>(this: &JsValue, f: impl FnOnce(&EventData) -> R) -> JsResult<R> {
    let o = this.as_object().ok_or_else(illegal)?;
    let d = o.downcast_ref::<EventData>().ok_or_else(illegal)?;
    Ok(f(&d))
}

/// [`with_event`] for a receiver whose interface satisfies `ok`.
fn with_kind<R>(
    this: &JsValue,
    ok: fn(Kind) -> bool,
    f: impl FnOnce(&EventData, &mut EvState) -> R,
) -> JsResult<R> {
    with_event(this, |e| {
        let mut st = e.st.borrow_mut();
        if ok(st.kind) {
            Ok(f(e, &mut st))
        } else {
            Err(illegal())
        }
    })?
}

/// [`with_kind`] for a method that answers `undefined`.
fn with_kind_mut(
    this: &JsValue,
    ok: fn(Kind) -> bool,
    f: impl FnOnce(&EventData, &mut EvState),
) -> JsResult<JsValue> {
    with_kind(this, ok, |e, st| {
        f(e, st);
        JsValue::undefined()
    })
}

fn js_str(s: &str) -> JsValue {
    JsString::from(s).into()
}

fn obj_or_null(o: &GcRefCell<Option<JsObject>>) -> JsValue {
    o.borrow().clone().map_or_else(JsValue::null, JsValue::from)
}

// ---- constructors ----

fn required_type(args: &[JsValue], iface: &str, ctx: &mut Context) -> JsResult<String> {
    if args.is_empty() {
        return Err(type_error(format!(
            "Failed to construct '{iface}': 1 argument required, but only 0 present."
        )));
    }
    Ok(args[0].to_string(ctx)?.to_std_string_escaped())
}

/// The dictionary argument at `i`: `None` for `undefined`/`null`, the object, or a `TypeError`.
fn dict_arg(args: &[JsValue], i: usize, iface: &str) -> JsResult<Option<JsObject>> {
    match args.get(i) {
        None => Ok(None),
        Some(v) if v.is_null_or_undefined() => Ok(None),
        Some(v) => v.as_object().map(Some).ok_or_else(|| {
            type_error(format!(
                "Failed to construct '{iface}': parameter {} is not of type 'dictionary'.",
                i + 1
            ))
        }),
    }
}

/// A dictionary member, `None` when the dictionary is absent or the member `undefined`.
fn member(d: &Option<JsObject>, name: &str, ctx: &mut Context) -> JsResult<Option<JsValue>> {
    let Some(d) = d else { return Ok(None) };
    let v = d.get(JsString::from(name), ctx)?;
    Ok((!v.is_undefined()).then_some(v))
}

fn bool_member(d: &Option<JsObject>, name: &str, ctx: &mut Context) -> JsResult<bool> {
    Ok(member(d, name, ctx)?.is_some_and(|v| v.to_boolean()))
}

fn num_member(d: &Option<JsObject>, name: &str, ctx: &mut Context) -> JsResult<f64> {
    match member(d, name, ctx)? {
        Some(v) => v.to_number(ctx),
        None => Ok(0.0),
    }
}

fn finite_member(
    d: &Option<JsObject>,
    name: &str,
    default: f64,
    ctx: &mut Context,
) -> JsResult<f64> {
    let Some(value) = member(d, name, ctx)? else {
        return Ok(default);
    };
    let n = value.to_number(ctx)?;
    if n.is_finite() {
        Ok(n)
    } else {
        Err(type_error(format!("{name} must be finite")))
    }
}
fn str_member(d: &Option<JsObject>, name: &str, ctx: &mut Context) -> JsResult<Option<String>> {
    match member(d, name, ctx)? {
        Some(v) => Ok(Some(v.to_string(ctx)?.to_std_string_escaped())),
        None => Ok(None),
    }
}

fn event_init(d: &Option<JsObject>, st: &mut EvState, ctx: &mut Context) -> JsResult<()> {
    st.bubbles = bool_member(d, "bubbles", ctx)?;
    st.cancelable = bool_member(d, "cancelable", ctx)?;
    st.composed = bool_member(d, "composed", ctx)?;
    Ok(())
}

fn ui_init(
    shared: &Rc<Shared>,
    d: &Option<JsObject>,
    st: &mut EvState,
    ctx: &mut Context,
) -> JsResult<()> {
    if let Some(v) = member(d, "detail", ctx)? {
        st.detail = v.to_i32(ctx)?;
    }
    if let Some(v) = member(d, "view", ctx)?
        && !v.is_null()
    {
        // `Window?`: only the global object is accepted.
        let ok = v.as_object().is_some_and(|o| shared.events.is_window(&o));
        if !ok {
            return Err(type_error(
                "Failed to construct 'UIEvent': member view is not of type 'Window'.",
            ));
        }
        st.view_window = true;
    }
    Ok(())
}

fn modifier_init(d: &Option<JsObject>, st: &mut EvState, ctx: &mut Context) -> JsResult<()> {
    st.alt = bool_member(d, "altKey", ctx)?;
    st.ctrl = bool_member(d, "ctrlKey", ctx)?;
    st.meta = bool_member(d, "metaKey", ctx)?;
    st.shift = bool_member(d, "shiftKey", ctx)?;
    Ok(())
}

/// `relatedTarget`: `EventTarget?`.
fn related_member(
    shared: &Rc<Shared>,
    d: &Option<JsObject>,
    iface: &str,
    ctx: &mut Context,
) -> JsResult<Option<JsObject>> {
    let Some(v) = member(d, "relatedTarget", ctx)? else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    match v.as_object() {
        Some(o) if target_of(shared, &o, ctx).is_some() => Ok(Some(o)),
        _ => Err(type_error(format!(
            "Failed to construct '{iface}': member relatedTarget is not of type 'EventTarget'."
        ))),
    }
}

/// The prototype for `new_target` (or the interface's own when `new.target.prototype` is not an
/// object).
fn proto_for(
    shared: &Rc<Shared>,
    new_target: &JsValue,
    kind: Kind,
    iface: &str,
    ctx: &mut Context,
) -> JsResult<JsObject> {
    let target = new_target
        .as_object()
        .filter(JsObject::is_constructor)
        .ok_or_else(|| {
            type_error(format!(
                "Failed to construct '{iface}': Please use the 'new' operator"
            ))
        })?;
    Ok(
        match target.get(js_string!("prototype"), ctx)?.as_object() {
            Some(p) => p,
            None => shared.protos.events.of(kind).clone(),
        },
    )
}

fn construct(
    kind: Kind,
    iface: &str,
    new_target: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let proto = proto_for(&shared, new_target, kind, iface, ctx)?;
    let ty = required_type(args, iface, ctx)?;
    let d = dict_arg(args, 1, iface)?;
    let mut st = EvState {
        kind,
        ty,
        time: shared.events.clock().stamp(),
        ..EvState::default()
    };
    event_init(&d, &mut st, ctx)?;
    let mut related = None;
    let mut detail = JsValue::null();
    match kind {
        Kind::Event => {}
        Kind::Error => {
            if let Some(v) = member(&d, "colno", ctx)? {
                st.colno = v.to_u32(ctx)?;
            }
            detail = member(&d, "error", ctx)?.unwrap_or_else(JsValue::null);
            st.filename = str_member(&d, "filename", ctx)?.unwrap_or_default();
            if let Some(v) = member(&d, "lineno", ctx)? {
                st.lineno = v.to_u32(ctx)?;
            }
            st.error_message = str_member(&d, "message", ctx)?.unwrap_or_default();
        }
        Kind::Custom => {
            if let Some(v) = member(&d, "detail", ctx)? {
                detail = v;
            }
        }
        Kind::Text => {
            ui_init(&shared, &d, &mut st, ctx)?;
            st.text_data = str_member(&d, "data", ctx)?.unwrap_or_default();
        }
        // `TransitionEventInit`, in WebIDL order.
        Kind::Animation => {
            st.property_name = str_member(&d, "animationName", ctx)?.unwrap_or_default();
            st.elapsed_time = finite_member(&d, "elapsedTime", 0., ctx)?;
            st.pseudo_element = str_member(&d, "pseudoElement", ctx)?.unwrap_or_default();
        }
        Kind::Transition => {
            st.elapsed_time = finite_member(&d, "elapsedTime", 0.0, ctx)?;
            st.property_name = str_member(&d, "propertyName", ctx)?.unwrap_or_default();
            st.pseudo_element = str_member(&d, "pseudoElement", ctx)?.unwrap_or_default();
        }
        Kind::Ui
        | Kind::Mouse
        | Kind::Pointer
        | Kind::Wheel
        | Kind::Keyboard
        | Kind::Focus
        | Kind::Input => {
            ui_init(&shared, &d, &mut st, ctx)?;
            match kind {
                Kind::Mouse | Kind::Pointer | Kind::Wheel => {
                    modifier_init(&d, &mut st, ctx)?;
                    if let Some(v) = member(&d, "button", ctx)? {
                        st.button = v.to_i32(ctx)? as i16;
                    }
                    if let Some(v) = member(&d, "buttons", ctx)? {
                        st.buttons = v.to_u32(ctx)? as u16;
                    }
                    st.movement = (
                        num_member(&d, "movementX", ctx)?,
                        num_member(&d, "movementY", ctx)?,
                    );
                    st.client_x = num_member(&d, "clientX", ctx)?;
                    st.client_y = num_member(&d, "clientY", ctx)?;
                    related = related_member(&shared, &d, iface, ctx)?;
                    st.screen_x = num_member(&d, "screenX", ctx)?;
                    st.screen_y = num_member(&d, "screenY", ctx)?;
                    st.page_x = st.client_x;
                    st.page_y = st.client_y;
                    st.offset_x = st.client_x;
                    st.offset_y = st.client_y;
                    if kind == Kind::Pointer {
                        st.height = finite_member(&d, "height", 1.0, ctx)?;
                        st.is_primary = bool_member(&d, "isPrimary", ctx)?;
                        if let Some(v) = member(&d, "pointerId", ctx)? {
                            st.pointer_id = v.to_i32(ctx)?;
                        }
                        st.pointer_type = str_member(&d, "pointerType", ctx)?.unwrap_or_default();
                        st.pressure = finite_member(&d, "pressure", 0.0, ctx)?;
                        st.tangential_pressure = finite_member(&d, "tangentialPressure", 0.0, ctx)?;
                        for (name, azimuth) in [("altitudeAngle", false), ("azimuthAngle", true)] {
                            if member(&d, name, ctx)?.is_some() {
                                let angle = finite_member(&d, name, 0.0, ctx)?;
                                *(if azimuth {
                                    &mut st.angles.1
                                } else {
                                    &mut st.angles.0
                                }) = Some(angle);
                            }
                        }
                        let (x, y) = (member(&d, "tiltX", ctx)?, member(&d, "tiltY", ctx)?);
                        if x.is_none() && y.is_none() && st.angles != (None, None) {
                            let altitude = st.angles.0.unwrap_or(std::f64::consts::FRAC_PI_2);
                            (st.tilt_x, st.tilt_y) =
                                angles_tilt(altitude, st.angles.1.unwrap_or(0.0));
                        }
                        if let Some(v) = x {
                            st.tilt_x = v.to_i32(ctx)?;
                        }
                        if let Some(v) = y {
                            st.tilt_y = v.to_i32(ctx)?;
                        }
                        if let Some(v) = member(&d, "twist", ctx)? {
                            st.twist = v.to_u32(ctx)?;
                        }
                        st.width = finite_member(&d, "width", 1.0, ctx)?;
                    } else if kind == Kind::Wheel {
                        if let Some(v) = member(&d, "deltaMode", ctx)? {
                            st.delta_mode = v.to_u32(ctx)?;
                        }
                        st.delta_x = finite_member(&d, "deltaX", 0.0, ctx)?;
                        st.delta_y = finite_member(&d, "deltaY", 0.0, ctx)?;
                        st.delta_z = finite_member(&d, "deltaZ", 0.0, ctx)?;
                    }
                }
                Kind::Keyboard => {
                    modifier_init(&d, &mut st, ctx)?;
                    st.code = str_member(&d, "code", ctx)?.unwrap_or_default();
                    st.composing = bool_member(&d, "isComposing", ctx)?;
                    if let Some(v) = member(&d, "keyCode", ctx)? {
                        st.key_code = v.to_u32(ctx)?
                    }
                    if let Some(v) = member(&d, "charCode", ctx)? {
                        st.char_code = v.to_u32(ctx)?
                    }
                    st.key = str_member(&d, "key", ctx)?.unwrap_or_default();
                    if let Some(v) = member(&d, "location", ctx)? {
                        st.location = v.to_u32(ctx)?;
                    }
                    st.repeat = bool_member(&d, "repeat", ctx)?;
                }
                Kind::Focus => {
                    related = related_member(&shared, &d, iface, ctx)?;
                }
                Kind::Input => {
                    st.data = match member(&d, "data", ctx)? {
                        Some(v) if !v.is_null() => Some(v.to_string(ctx)?.to_std_string_escaped()),
                        _ => None,
                    };
                    st.input_type = str_member(&d, "inputType", ctx)?.unwrap_or_default();
                    st.composing = bool_member(&d, "isComposing", ctx)?;
                }
                _ => {}
            }
        }
    }
    let data = EventData::new(st);
    *data.related.borrow_mut() = related;
    *data.detail.borrow_mut() = detail;
    Ok(JsObject::from_proto_and_data(proto, data).into())
}

// ---- Event ----

const PHASES: [(&str, i32); 4] = [
    ("NONE", 0),
    ("CAPTURING_PHASE", 1),
    ("AT_TARGET", 2),
    ("BUBBLING_PHASE", 3),
];

fn event_members(b: &mut ConstructorBuilder<'_>) {
    for (name, v) in PHASES {
        b.static_property(JsString::from(name), v, Attribute::ENUMERABLE);
        b.property(JsString::from(name), v, Attribute::ENUMERABLE);
    }
    getter(b, "type", |this, _, _| {
        with_event(this, |e| js_str(&e.st.borrow().ty))
    });
    getter(b, "target", |this, _, _| {
        with_event(this, |e| obj_or_null(&e.target))
    });
    getter(b, "srcElement", |this, _, _| {
        with_event(this, |e| obj_or_null(&e.target))
    });
    getter(b, "currentTarget", |this, _, _| {
        with_event(this, |e| obj_or_null(&e.current))
    });
    getter(b, "eventPhase", |this, _, _| {
        with_event(this, |e| JsValue::from(i32::from(e.st.borrow().phase)))
    });
    getter(b, "bubbles", |this, _, _| {
        with_event(this, |e| JsValue::from(e.st.borrow().bubbles))
    });
    getter(b, "cancelable", |this, _, _| {
        with_event(this, |e| JsValue::from(e.st.borrow().cancelable))
    });
    getter(b, "composed", |this, _, _| {
        with_event(this, |e| JsValue::from(e.st.borrow().composed))
    });
    getter(b, "defaultPrevented", |this, _, _| {
        with_event(this, |e| JsValue::from(e.st.borrow().canceled))
    });
    getter(b, "isTrusted", |this, _, _| {
        with_event(this, |e| JsValue::from(e.st.borrow().trusted))
    });
    getter(b, "timeStamp", |this, _, ctx| {
        crate::event_loop::PageClock::of(ctx).note_read();
        with_event(this, |e| JsValue::from(e.st.borrow().time))
    });
    super::accessor(
        b,
        "returnValue",
        |this, _, _| with_event(this, |e| JsValue::from(!e.st.borrow().canceled)),
        |this, args, _| {
            with_event(this, |e| {
                // Setting it to `false` is `preventDefault()`; `true` does nothing.
                if e.st.borrow().ty == "beforeunload"
                    || args.first().is_some_and(|v| !v.to_boolean())
                {
                    e.cancel();
                }
                JsValue::undefined()
            })
        },
    );
    super::accessor(
        b,
        "cancelBubble",
        |this, _, _| with_event(this, |e| JsValue::from(e.st.borrow().stop)),
        |this, args, _| {
            with_event(this, |e| {
                if args.first().is_some_and(JsValue::to_boolean) {
                    e.st.borrow_mut().stop = true;
                }
                JsValue::undefined()
            })
        },
    );
    method(b, "stopPropagation", 0, |this, _, _| {
        with_event(this, |e| {
            e.st.borrow_mut().stop = true;
            JsValue::undefined()
        })
    });
    method(b, "stopImmediatePropagation", 0, |this, _, _| {
        with_event(this, |e| {
            let mut st = e.st.borrow_mut();
            st.stop = true;
            st.stop_imm = true;
            JsValue::undefined()
        })
    });
    method(b, "preventDefault", 0, |this, _, _| {
        with_event(this, |e| {
            e.cancel();
            JsValue::undefined()
        })
    });
    method(b, "composedPath", 0, |this, _, ctx| {
        let shared = shared_of(ctx)?;
        let obj = this.as_object().ok_or_else(illegal)?;
        obj.downcast_ref::<EventData>().ok_or_else(illegal)?;
        events::composed_path(&shared, &obj, ctx)
    });
    // `initEvent` (legacy): re-initialises an event that is not being dispatched.
    method(b, "initEvent", 1, |this, args, ctx| {
        if args.is_empty() {
            return Err(type_error(
                "Failed to execute 'initEvent' on 'Event': 1 argument required, but only 0 present.",
            ));
        }
        let init = legacy_init(args, ctx)?;
        with_event(this, |e| {
            init.apply(&mut e.st.borrow_mut());
            JsValue::undefined()
        })
    });
}

/// The arguments every `init…Event()` method starts with.
struct LegacyInit {
    ty: String,
    bubbles: bool,
    cancelable: bool,
}

fn legacy_init(args: &[JsValue], ctx: &mut Context) -> JsResult<LegacyInit> {
    args.first()
        .ok_or_else(|| type_error("1 argument required, but only 0 present."))?;
    legacy_init_optional(args, ctx)
}

/// [`legacy_init`] for interfaces whose `type` argument has a default of `""`.
fn legacy_init_optional(args: &[JsValue], ctx: &mut Context) -> JsResult<LegacyInit> {
    let ty = match args.first() {
        Some(v) if !v.is_undefined() => v.to_string(ctx)?.to_std_string_escaped(),
        _ => String::new(),
    };
    Ok(LegacyInit {
        ty,
        bubbles: args.get(1).is_some_and(JsValue::to_boolean),
        cancelable: args.get(2).is_some_and(JsValue::to_boolean),
    })
}

/// `LegacyInit` and the remaining fields of an event, for the `initMessageEvent()` hook of
/// script-defined interfaces: converts the first three arguments and re-initialises `this` when
/// it is not being dispatched. Answers whether the event changed.
pub(super) fn restart_event(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let init = legacy_init_optional(args, ctx)?;
    let applied = with_event(this, |e| {
        let mut st = e.st.borrow_mut();
        init.apply(&mut st)
    })?;
    Ok(applied.into())
}

/// `initCompositionEvent()`: converts its arguments and re-initialises the UI event, answering
/// the new `data` (or `null` when the event is being dispatched).
pub(super) fn init_composition_event(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let init = legacy_init(args, ctx)?;
    let view = legacy_view(args.get(3), ctx)?;
    let data = match args.get(4) {
        Some(v) if !v.is_undefined() => v.to_string(ctx)?,
        _ => js_string!(""),
    };
    let applied = with_event(this, |e| -> JsResult<bool> {
        let mut st = e.st.borrow_mut();
        if st.kind != Kind::Ui {
            return Err(illegal());
        }
        Ok(init.apply(&mut st))
    })??;
    if !applied {
        return Ok(JsValue::null());
    }
    with_event(this, |e| {
        e.st.borrow_mut().view_window = view;
    })?;
    Ok(data.into())
}

impl LegacyInit {
    /// The standard's "initialize an event". `false` while it is being dispatched: the caller
    /// changes nothing then.
    fn apply(self, st: &mut EvState) -> bool {
        if st.dispatching {
            return false;
        }
        st.uninitialized = false;
        st.ty = self.ty;
        st.bubbles = self.bubbles;
        st.cancelable = self.cancelable;
        st.canceled = false;
        st.stop = false;
        st.stop_imm = false;
        st.trusted = false;
        true
    }
}

/// The `view` argument of the legacy methods: whether it is the window.
fn legacy_view(v: Option<&JsValue>, ctx: &mut Context) -> JsResult<bool> {
    let shared = shared_of(ctx)?;
    match v {
        None => Ok(false),
        Some(v) if v.is_null_or_undefined() => Ok(false),
        Some(v) => match v.as_object() {
            Some(o) if shared.events.is_window(&o) => Ok(true),
            _ => Err(type_error("The view is not of type 'Window'.")),
        },
    }
}

/// A method of the event interface `RECORDS[index]`: checks the brand and changes the event when
/// it is not being dispatched.
fn with_record_mut(
    this: &JsValue,
    index: usize,
    f: impl FnOnce(&EventData, &mut EvState),
) -> JsResult<JsValue> {
    let o = this.as_object().ok_or_else(illegal)?;
    let e = o.downcast_ref::<EventData>().ok_or_else(illegal)?;
    let mut st = e.st.borrow_mut();
    if e.record.get() != Some(index) {
        return Err(illegal());
    }
    f(&e, &mut st);
    Ok(JsValue::undefined())
}

/// `StorageEvent.prototype.initStorageEvent()` (HTML §11.3.2): all arguments are optional.
fn storage_event_init(b: &mut ConstructorBuilder<'_>, index: usize) {
    let f = NativeFunction::from_copy_closure(move |this, args, ctx| {
        let init = legacy_init_optional(args, ctx)?;
        let nullable = |i: usize, ctx: &mut Context| -> JsResult<JsValue> {
            match args.get(i) {
                Some(v) if !v.is_undefined() && !v.is_null() => Ok(v.to_string(ctx)?.into()),
                _ => Ok(JsValue::null()),
            }
        };
        let key = nullable(3, ctx)?;
        let old_value = nullable(4, ctx)?;
        let new_value = nullable(5, ctx)?;
        let url: JsValue = match args.get(6) {
            Some(v) if !v.is_undefined() => v.to_string(ctx)?.into(),
            _ => js_string!("").into(),
        };
        let storage: JsValue = match args.get(7) {
            Some(v) if !v.is_undefined() && !v.is_null() => {
                let ok = v
                    .as_object()
                    .is_some_and(|o| super::storage::is_storage(&o));
                if !ok {
                    return Err(type_error(
                        "Failed to execute 'initStorageEvent' on 'StorageEvent': parameter 8 is not of type 'Storage'.",
                    ));
                }
                v.clone()
            }
            _ => JsValue::null(),
        };
        // The member order of the interface: key, newValue, oldValue, storageArea, url.
        with_record_mut(this, index, |e, st| {
            if init.apply(st) {
                *e.values.borrow_mut() = vec![key, new_value, old_value, storage, url];
            }
        })
    });
    super::shown_method(b, f, "initStorageEvent", 0);
}

/// `document.createEvent(interface)` (DOM §4.5): an event of the interface that the legacy name
/// stands for. It cannot be dispatched before one of its `init…Event()` methods is called.
pub(super) fn create_event(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    super::this_document(this)?;
    let name = args
        .first()
        .ok_or_else(|| {
            type_error(
                "Failed to execute 'createEvent' on 'Document': 1 argument required, but only 0 present.",
            )
        })?
        .to_string(ctx)?
        .to_std_string_lossy()
        .to_ascii_lowercase();
    let kind = match name.as_str() {
        "event" | "events" | "htmlevents" | "svgevents" => Kind::Event,
        "customevent" => Kind::Custom,
        "uievent" | "uievents" => Kind::Ui,
        "mouseevent" | "mouseevents" => Kind::Mouse,
        "keyboardevent" => Kind::Keyboard,
        "focusevent" => Kind::Focus,
        // These interfaces are defined in script: the page's own constructor makes the object. A
        // name without an interface here gives a plain event.
        "touchevent" if !super::platform::exposes_touch(ctx) => {
            return Err(shared.exc(
                "NotSupportedError",
                "The provided event type ('touchevent') is invalid.",
            ));
        }
        "beforeunloadevent" => Kind::Event,
        "textevent" => Kind::Text,
        "compositionevent"
        | "devicemotionevent"
        | "deviceorientationevent"
        | "dragevent"
        | "hashchangeevent"
        | "messageevent"
        | "storageevent"
        | "touchevent" => {
            let class = match name.as_str() {
                "compositionevent" => "CompositionEvent",
                "dragevent" => "DragEvent",
                "hashchangeevent" => "HashChangeEvent",
                "messageevent" => "MessageEvent",
                "storageevent" => "StorageEvent",
                "touchevent" => "TouchEvent",
                "devicemotionevent" => "DeviceMotionEvent",
                _ => "DeviceOrientationEvent",
            };
            let made = ctx
                .global_object()
                .get(js_string!(class), ctx)?
                .as_object()
                .filter(JsObject::is_constructor)
                .map(|c| c.construct(&[js_string!().into()], None, ctx))
                .transpose()?;
            if let Some(event) = made {
                let is_event = event.downcast_ref::<EventData>().map(|data| {
                    data.st.borrow_mut().uninitialized = true;
                });
                if is_event.is_some() {
                    return Ok(event.into());
                }
            }
            Kind::Event
        }
        _ => {
            return Err(shared.exc(
                "NotSupportedError",
                format!("The provided event type ('{name}') is invalid."),
            ));
        }
    };
    let st = EvState {
        kind,
        time: shared.events.clock().stamp(),
        uninitialized: true,
        ..EvState::default()
    };
    let protos = &shared.protos.events;
    let proto = match name.as_str() {
        "beforeunloadevent" => protos.records.get("beforeunload"),
        _ => None,
    };
    let proto = proto.unwrap_or_else(|| protos.of(kind)).clone();
    Ok(JsObject::from_proto_and_data(proto, EventData::new(st)).into())
}

fn method(b: &mut ConstructorBuilder<'_>, name: &'static str, len: usize, f: Native) {
    super::method(b, name, len, f);
}

// ---- subinterfaces ----

fn error_event_members(b: &mut ConstructorBuilder<'_>) {
    getter(b, "message", |this, _, _| {
        with_kind(this, |k| k == Kind::Error, |_, s| js_str(&s.error_message))
    });
    getter(b, "filename", |this, _, _| {
        with_kind(this, |k| k == Kind::Error, |_, s| js_str(&s.filename))
    });
    getter(b, "lineno", |this, _, _| {
        with_kind(this, |k| k == Kind::Error, |_, s| s.lineno.into())
    });
    getter(b, "colno", |this, _, _| {
        with_kind(this, |k| k == Kind::Error, |_, s| s.colno.into())
    });
    getter(b, "error", |this, _, _| {
        with_kind(this, |k| k == Kind::Error, |e, _| e.detail.borrow().clone())
    });
}

fn custom_event_members(b: &mut ConstructorBuilder<'_>) {
    getter(b, "detail", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Custom,
            |e, _| e.detail.borrow().clone(),
        )
    });
    method(b, "initCustomEvent", 1, |this, args, ctx| {
        let init = legacy_init(args, ctx)?;
        let detail = args.get(3).cloned().unwrap_or_else(JsValue::null);
        with_kind_mut(
            this,
            |k| k == Kind::Custom,
            |e, st| {
                if init.apply(st) {
                    *e.detail.borrow_mut() = detail;
                }
            },
        )
    });
}

fn ui_event_members(b: &mut ConstructorBuilder<'_>) {
    getter(b, "view", |this, _, ctx| {
        let shared = shared_of(ctx)?;
        with_kind(this, Kind::is_ui, |_, st| {
            if st.view_window {
                shared.events.window().clone().into()
            } else {
                JsValue::null()
            }
        })
    });
    getter(b, "detail", |this, _, _| {
        with_kind(this, Kind::is_ui, |_, st| JsValue::from(st.detail))
    });
    // Legacy: the pressed button counted from 1 (0 for none, as a pointer event's button is -1
    // when none changed), or the key's code.
    getter(b, "which", |this, _, _| {
        with_kind(this, Kind::is_ui, |_, st| {
            if st.kind == Kind::Keyboard {
                st.char_code.max(st.key_code).into()
            } else if st.kind.is_mouse() {
                (i32::from(st.button) + 1).max(0).into()
            } else {
                0.into()
            }
        })
    });
    method(b, "initUIEvent", 1, |this, args, ctx| {
        let init = legacy_init(args, ctx)?;
        let view = legacy_view(args.get(3), ctx)?;
        let detail = args.get(4).map_or(Ok(0), |v| v.to_i32(ctx))?;
        with_kind_mut(this, Kind::is_ui, |_, st| {
            if init.apply(st) {
                st.view_window = view;
                st.detail = detail;
            }
        })
    });
}

macro_rules! mouse_num {
    ($b:expr, $name:literal, $field:ident) => {
        getter($b, $name, |this, _, _| {
            with_kind(this, Kind::is_mouse, |_, st| JsValue::from(st.$field))
        });
    };
}

macro_rules! modifier {
    ($b:expr, $name:literal, $field:ident) => {
        getter($b, $name, |this, _, _| {
            with_kind(this, Kind::has_modifiers, |_, st| JsValue::from(st.$field))
        });
    };
}

fn mouse_event_members(b: &mut ConstructorBuilder<'_>) {
    mouse_num!(b, "screenX", screen_x);
    mouse_num!(b, "screenY", screen_y);
    getter(b, "movementX", |this, _, _| {
        with_kind(this, Kind::is_mouse, |_, s| s.movement.0.into())
    });
    getter(b, "movementY", |this, _, _| {
        with_kind(this, Kind::is_mouse, |_, s| s.movement.1.into())
    });
    mouse_num!(b, "clientX", client_x);
    mouse_num!(b, "clientY", client_y);
    mouse_num!(b, "x", client_x);
    mouse_num!(b, "y", client_y);
    mouse_num!(b, "pageX", page_x);
    mouse_num!(b, "pageY", page_y);
    mouse_num!(b, "offsetX", offset_x);
    mouse_num!(b, "offsetY", offset_y);
    getter(b, "button", |this, _, _| {
        with_kind(this, Kind::is_mouse, |_, st| {
            JsValue::from(i32::from(st.button))
        })
    });
    getter(b, "buttons", |this, _, _| {
        with_kind(this, Kind::is_mouse, |_, st| {
            JsValue::from(i32::from(st.buttons))
        })
    });
    modifier_method(b);
    modifier!(b, "ctrlKey", ctrl);
    modifier!(b, "shiftKey", shift);
    modifier!(b, "altKey", alt);
    modifier!(b, "metaKey", meta);
    getter(b, "relatedTarget", |this, _, _| {
        with_kind(this, Kind::is_mouse, |e, _| obj_or_null(&e.related))
    });
    // Legacy aliases: the element the pointer comes from and goes to.
    getter(b, "fromElement", |this, _, _| {
        with_kind(this, Kind::is_mouse, |e, st| {
            obj_or_null(if leaves(&st.ty) {
                &e.target
            } else {
                &e.related
            })
        })
    });
    getter(b, "toElement", |this, _, _| {
        with_kind(this, Kind::is_mouse, |e, st| {
            obj_or_null(if leaves(&st.ty) {
                &e.related
            } else {
                &e.target
            })
        })
    });
    mouse_num!(b, "layerX", offset_x);
    mouse_num!(b, "layerY", offset_y);
    method(b, "initMouseEvent", 1, |this, args, ctx| {
        let init = legacy_init(args, ctx)?;
        let view = legacy_view(args.get(3), ctx)?;
        // detail, screenX, screenY, clientX, clientY
        let mut n = [0; 5];
        for (n, v) in n.iter_mut().zip(args.iter().skip(4)) {
            *n = v.to_i32(ctx)?;
        }
        let flag = |i: usize| args.get(i).is_some_and(JsValue::to_boolean);
        let (ctrl, alt, shift, meta) = (flag(9), flag(10), flag(11), flag(12));
        let button = args.get(13).map_or(Ok(0), |v| v.to_i32(ctx))? as i16;
        let related = match args.get(14) {
            None => None,
            Some(v) if v.is_null_or_undefined() => None,
            Some(v) => {
                let shared = shared_of(ctx)?;
                let target = v
                    .as_object()
                    .filter(|o| target_of(&shared, o, ctx).is_some())
                    .ok_or_else(|| type_error("relatedTarget is not of type 'EventTarget'."))?;
                Some(target)
            }
        };
        with_kind_mut(this, Kind::is_mouse, |e, st| {
            if init.apply(st) {
                st.view_window = view;
                st.detail = n[0];
                (st.screen_x, st.screen_y) = (n[1].into(), n[2].into());
                (st.client_x, st.client_y) = (n[3].into(), n[4].into());
                (st.page_x, st.page_y) = (st.client_x, st.client_y);
                (st.offset_x, st.offset_y) = (st.client_x, st.client_y);
                (st.ctrl, st.alt, st.shift, st.meta) = (ctrl, alt, shift, meta);
                st.button = button;
                *e.related.borrow_mut() = related;
            }
        })
    });
}

/// Whether the pointer leaves the target of a mouse event of this type.
fn leaves(ty: &str) -> bool {
    matches!(
        ty,
        "mouseout" | "mouseleave" | "pointerout" | "pointerleave"
    )
}

fn modifier_method(b: &mut ConstructorBuilder<'_>) {
    method(b, "getModifierState", 1, |this, args, ctx| {
        let key = args
            .first()
            .ok_or_else(|| type_error("Missing modifier key"))?
            .to_string(ctx)?
            .to_std_string_escaped();
        with_kind(this, Kind::has_modifiers, |_, st| {
            JsValue::from(match key.as_str() {
                "Control" => st.ctrl,
                "Alt" => st.alt,
                "Meta" => st.meta,
                "Shift" => st.shift,
                _ => false,
            })
        })
    });
}
fn pointer_event_members(b: &mut ConstructorBuilder<'_>) {
    // The host sends every move on its own: there is nothing coalesced or predicted.
    for name in ["getCoalescedEvents", "getPredictedEvents"] {
        method(b, name, 0, |this, _, ctx| {
            with_kind(this, |k| k == Kind::Pointer, |_, _| JsValue::null())?;
            Ok(boa_engine::object::builtins::JsArray::new(ctx)?.into())
        });
    }
    getter(b, "height", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| JsValue::from(st.height),
        )
    });
    getter(b, "isPrimary", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| JsValue::from(st.is_primary),
        )
    });
    getter(b, "pointerId", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| JsValue::from(st.pointer_id),
        )
    });
    getter(b, "pointerType", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| js_str(&st.pointer_type),
        )
    });
    getter(b, "pressure", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| JsValue::from(st.pressure),
        )
    });
    getter(b, "tangentialPressure", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| JsValue::from(st.tangential_pressure),
        )
    });
    getter(b, "altitudeAngle", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| {
                let given = st.angles.0;
                given
                    .unwrap_or_else(|| tilt_angles(st.tilt_x, st.tilt_y).0)
                    .into()
            },
        )
    });
    getter(b, "azimuthAngle", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| {
                let given = st.angles.1;
                given
                    .unwrap_or_else(|| tilt_angles(st.tilt_x, st.tilt_y).1)
                    .into()
            },
        )
    });
    getter(b, "tiltX", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| JsValue::from(st.tilt_x),
        )
    });
    getter(b, "tiltY", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| JsValue::from(st.tilt_y),
        )
    });
    getter(b, "twist", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| JsValue::from(st.twist),
        )
    });
    getter(b, "width", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Pointer,
            |_, st| JsValue::from(st.width),
        )
    });
}
fn wheel_delta(this: &JsValue, delta: fn(&EvState) -> f64) -> JsResult<JsValue> {
    with_kind(
        this,
        |k| k == Kind::Wheel,
        |_, s| {
            let scale = if s.delta_mode == 0 { -1.2 } else { -40. };
            ((delta(s) * scale).round() as i32).into()
        },
    )
}

fn wheel_event_members(b: &mut ConstructorBuilder<'_>) {
    for (name, v) in [
        ("DOM_DELTA_PIXEL", 0),
        ("DOM_DELTA_LINE", 1),
        ("DOM_DELTA_PAGE", 2),
    ] {
        b.static_property(JsString::from(name), v, Attribute::ENUMERABLE);
        b.property(JsString::from(name), v, Attribute::ENUMERABLE);
    }
    // Legacy: the opposite sign, and 120 for one notch of a wheel (which scrolls 100 px here).
    getter(b, "wheelDelta", |this, _, _| {
        wheel_delta(this, |s| {
            if s.delta_y == 0. {
                s.delta_x
            } else {
                s.delta_y
            }
        })
    });
    getter(b, "wheelDeltaX", |this, _, _| {
        wheel_delta(this, |s| s.delta_x)
    });
    getter(b, "wheelDeltaY", |this, _, _| {
        wheel_delta(this, |s| s.delta_y)
    });
    getter(b, "deltaMode", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Wheel,
            |_, st| JsValue::from(st.delta_mode),
        )
    });
    getter(b, "deltaX", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Wheel,
            |_, st| JsValue::from(st.delta_x),
        )
    });
    getter(b, "deltaY", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Wheel,
            |_, st| JsValue::from(st.delta_y),
        )
    });
    getter(b, "deltaZ", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Wheel,
            |_, st| JsValue::from(st.delta_z),
        )
    });
}
fn keyboard_event_members(b: &mut ConstructorBuilder<'_>) {
    method(b, "initKeyboardEvent", 1, |this, args, ctx| {
        let init = legacy_init(args, ctx)?;
        let view = legacy_view(args.get(3), ctx)?;
        let key = match args.get(4) {
            Some(v) => v.to_string(ctx)?.to_std_string_escaped(),
            None => String::new(),
        };
        let location = args.get(5).map_or(Ok(0), |v| v.to_u32(ctx))?;
        let flag = |i: usize| args.get(i).is_some_and(JsValue::to_boolean);
        let (ctrl, alt, shift, meta) = (flag(6), flag(7), flag(8), flag(9));
        with_kind_mut(
            this,
            |k| k == Kind::Keyboard,
            |_, st| {
                if init.apply(st) {
                    st.view_window = view;
                    (st.key, st.location) = (key, location);
                    (st.ctrl, st.alt, st.shift, st.meta) = (ctrl, alt, shift, meta);
                }
            },
        )
    });
    getter(b, "keyCode", |this, _, _| {
        with_kind(this, |k| k == Kind::Keyboard, |_, s| s.key_code.into())
    });
    getter(b, "charCode", |this, _, _| {
        with_kind(this, |k| k == Kind::Keyboard, |_, s| s.char_code.into())
    });
    for (name, v) in [
        ("DOM_KEY_LOCATION_STANDARD", 0),
        ("DOM_KEY_LOCATION_LEFT", 1),
        ("DOM_KEY_LOCATION_RIGHT", 2),
        ("DOM_KEY_LOCATION_NUMPAD", 3),
    ] {
        b.static_property(JsString::from(name), v, Attribute::ENUMERABLE);
        b.property(JsString::from(name), v, Attribute::ENUMERABLE);
    }
    getter(b, "key", |this, _, _| {
        with_kind(this, |k| k == Kind::Keyboard, |_, st| js_str(&st.key))
    });
    getter(b, "code", |this, _, _| {
        with_kind(this, |k| k == Kind::Keyboard, |_, st| js_str(&st.code))
    });
    getter(b, "location", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Keyboard,
            |_, st| JsValue::from(st.location),
        )
    });
    getter(b, "repeat", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Keyboard,
            |_, st| JsValue::from(st.repeat),
        )
    });
    getter(b, "isComposing", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Keyboard,
            |_, st| JsValue::from(st.composing),
        )
    });
    modifier_method(b);
    modifier!(b, "ctrlKey", ctrl);
    modifier!(b, "shiftKey", shift);
    modifier!(b, "altKey", alt);
    modifier!(b, "metaKey", meta);
}

fn focus_event_members(b: &mut ConstructorBuilder<'_>) {
    getter(b, "relatedTarget", |this, _, _| {
        with_kind(this, |k| k == Kind::Focus, |e, _| obj_or_null(&e.related))
    });
}

fn transition_event_members(b: &mut ConstructorBuilder<'_>) {
    getter(b, "propertyName", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Transition,
            |_, st| js_str(&st.property_name),
        )
    });
    getter(b, "elapsedTime", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Transition,
            |_, st| JsValue::from(st.elapsed_time),
        )
    });
    getter(b, "pseudoElement", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Transition,
            |_, st| js_str(&st.pseudo_element),
        )
    });
}

fn animation_event_members(b: &mut ConstructorBuilder<'_>) {
    getter(b, "animationName", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Animation,
            |_, st| js_str(&st.property_name),
        )
    });
    getter(b, "elapsedTime", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Animation,
            |_, st| JsValue::from(st.elapsed_time),
        )
    });
    getter(b, "pseudoElement", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Animation,
            |_, st| js_str(&st.pseudo_element),
        )
    });
}

fn text_event_members(b: &mut ConstructorBuilder<'_>) {
    getter(b, "data", |this, _, _| {
        with_kind(this, |k| k == Kind::Text, |_, st| js_str(&st.text_data))
    });
    method(b, "initTextEvent", 1, |this, args, ctx| {
        let init = legacy_init(args, ctx)?;
        let view = legacy_view(args.get(3), ctx)?;
        let data = match args.get(4) {
            Some(v) if !v.is_undefined() => v.to_string(ctx)?.to_std_string_escaped(),
            _ => String::new(),
        };
        with_kind_mut(
            this,
            |k| k == Kind::Text,
            |_, st| {
                if init.apply(st) {
                    st.view_window = view;
                    st.text_data = data;
                }
            },
        )
    });
}

fn input_event_members(b: &mut ConstructorBuilder<'_>) {
    getter(b, "data", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Input,
            |_, st| st.data.as_deref().map_or_else(JsValue::null, js_str),
        )
    });
    getter(b, "inputType", |this, _, _| {
        with_kind(this, |k| k == Kind::Input, |_, st| js_str(&st.input_type))
    });
    getter(b, "isComposing", |this, _, _| {
        with_kind(
            this,
            |k| k == Kind::Input,
            |_, st| JsValue::from(st.composing),
        )
    });
}

/// Defines one constructible interface below `parent` (`None` for `Event`).
fn define(
    ctx: &mut Context,
    name: &'static str,
    ctor: NativeFunction,
    length: usize,
    parent: Option<(&JsObject, &JsObject)>,
    members: impl FnOnce(&mut ConstructorBuilder<'_>),
) -> JsResult<(JsObject, JsObject)> {
    let mut b = ConstructorBuilder::new(ctx, ctor);
    b.name(name).length(length);
    if let Some((pctor, pproto)) = parent {
        b.inherit(Some(pproto.clone()))
            .custom_prototype(Some(pctor.clone()));
    }
    members(&mut b);
    let c = b.build();
    let ctor: JsObject = c.constructor();
    ctx.register_global_property(
        JsString::from(name),
        ctor.clone(),
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )?;
    Ok((ctor, c.prototype()))
}

/// Defines the event interfaces and returns their prototypes.
pub(super) fn install(ctx: &mut Context, dispatch: JsObject) -> JsResult<EventProtos> {
    macro_rules! ctor {
        ($kind:expr, $name:literal) => {
            NativeFunction::from_fn_ptr(|nt, args, ctx| construct($kind, $name, nt, args, ctx))
        };
    }
    let (event_c, event_p) = define(
        ctx,
        "Event",
        ctor!(Kind::Event, "Event"),
        1,
        None,
        event_members,
    )?;
    let (_, error_p) = define(
        ctx,
        "ErrorEvent",
        ctor!(Kind::Error, "ErrorEvent"),
        1,
        Some((&event_c, &event_p)),
        error_event_members,
    )?;
    let (_, custom_p) = define(
        ctx,
        "CustomEvent",
        ctor!(Kind::Custom, "CustomEvent"),
        1,
        Some((&event_c, &event_p)),
        custom_event_members,
    )?;
    let (ui_c, ui_p) = define(
        ctx,
        "UIEvent",
        ctor!(Kind::Ui, "UIEvent"),
        1,
        Some((&event_c, &event_p)),
        ui_event_members,
    )?;
    let (mouse_c, mouse_p) = define(
        ctx,
        "MouseEvent",
        ctor!(Kind::Mouse, "MouseEvent"),
        1,
        Some((&ui_c, &ui_p)),
        mouse_event_members,
    )?;
    let (_, pointer_p) = define(
        ctx,
        "PointerEvent",
        ctor!(Kind::Pointer, "PointerEvent"),
        1,
        Some((&mouse_c, &mouse_p)),
        pointer_event_members,
    )?;
    let (_, wheel_p) = define(
        ctx,
        "WheelEvent",
        ctor!(Kind::Wheel, "WheelEvent"),
        1,
        Some((&mouse_c, &mouse_p)),
        wheel_event_members,
    )?;
    let (_, keyboard_p) = define(
        ctx,
        "KeyboardEvent",
        ctor!(Kind::Keyboard, "KeyboardEvent"),
        1,
        Some((&ui_c, &ui_p)),
        keyboard_event_members,
    )?;
    let (_, focus_p) = define(
        ctx,
        "FocusEvent",
        ctor!(Kind::Focus, "FocusEvent"),
        1,
        Some((&ui_c, &ui_p)),
        focus_event_members,
    )?;
    let (_, input_p) = define(
        ctx,
        "InputEvent",
        ctor!(Kind::Input, "InputEvent"),
        1,
        Some((&ui_c, &ui_p)),
        input_event_members,
    )?;
    let (_, text_p) = define(
        ctx,
        "TextEvent",
        ctor!(Kind::Text, "TextEvent"),
        1,
        Some((&ui_c, &ui_p)),
        text_event_members,
    )?;
    let (_, transition_p) = define(
        ctx,
        "TransitionEvent",
        ctor!(Kind::Transition, "TransitionEvent"),
        1,
        Some((&event_c, &event_p)),
        transition_event_members,
    )?;
    let (_, animation_p) = define(
        ctx,
        "AnimationEvent",
        ctor!(Kind::Animation, "AnimationEvent"),
        1,
        Some((&event_c, &event_p)),
        animation_event_members,
    )?;
    let mut records = HashMap::new();
    for (index, record) in RECORDS.iter().enumerate() {
        let ctor = NativeFunction::from_copy_closure(move |nt, args, ctx| {
            construct_record(index, nt, args, ctx)
        });
        let parent = Some((&event_c, &event_p));
        let (_, proto) = define(ctx, record.0, ctor, 1, parent, |b| {
            record_members(b, index);
            if record.0 == "StorageEvent" {
                storage_event_init(b, index);
            }
        })?;
        if !record.1.is_empty() {
            records.insert(record.1, proto);
        }
    }
    // `beforeunload` has an interface without a constructor.
    let illegal_ctor =
        NativeFunction::from_fn_ptr(|_, _, _| Err(type_error("Illegal constructor")));
    let (_, unload_p) = define(
        ctx,
        "BeforeUnloadEvent",
        illegal_ctor,
        0,
        Some((&event_c, &event_p)),
        |b| {
            // A trusted event with a text asks whether to stay: the host reads that as canceled.
            super::accessor(
                b,
                "returnValue",
                |this, _, _| {
                    with_event(this, |e| match &*e.detail.borrow() {
                        v if v.is_string() => v.clone(),
                        _ => js_string!("").into(),
                    })
                },
                |this, args, ctx| {
                    let text = args.first().cloned().unwrap_or_default().to_string(ctx)?;
                    with_event(this, |e| {
                        *e.detail.borrow_mut() = text.into();
                        if e.st.borrow().trusted {
                            e.cancel();
                        }
                        JsValue::undefined()
                    })
                },
            );
        },
    )?;
    records.insert("beforeunload", unload_p);
    Ok(EventProtos {
        dispatch,
        records,
        event: event_p,
        custom: custom_p,
        error: error_p,
        ui: ui_p,
        mouse: mouse_p,
        pointer: pointer_p,
        wheel: wheel_p,
        keyboard: keyboard_p,
        focus: focus_p,
        input: input_p,
        text: text_p,
        transition: transition_p,
        animation: animation_p,
    })
}

// Private to a single dispatch. The host sees only plain error reports.
pub(super) struct Thrown {
    message: String,
    filename: String,
    line: u32,
    column: u32,
    value: JsValue,
}

// Boa exposes script positions via formatted stack frames. When absent,
// leave both fields at zero rather than attributing code to another file.
fn position(text: &str) -> Option<(u32, u32)> {
    text.lines().skip(1).find_map(|s| {
        let mut parts = s
            .trim()
            .strip_prefix("at ")?
            .trim_end_matches(')')
            .rsplit(':');
        let column = parts.next()?.parse().ok()?;
        let line = parts.next()?.parse().ok()?;
        Some((line, column))
    })
}

/// The report of a muted error: `Script error.`, no URL, no position, `error` null.
pub(super) fn muted_info() -> Thrown {
    Thrown {
        message: events::MUTED_MESSAGE.into(),
        filename: String::new(),
        line: 0,
        column: 0,
        value: JsValue::null(),
    }
}

/// The full report of `e`, thrown by script from `filename`; `value` is the thrown value.
pub(super) fn thrown_info(e: &crate::JsError, filename: &str, value: JsValue) -> Thrown {
    let text = e.to_string();
    let (line, column) = position(&text).unwrap_or_default();
    Thrown {
        message: text
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(4096)
            .collect(),
        filename: filename.into(),
        line,
        column,
        value,
    }
}

impl crate::JsCtx<'_> {
    /// Report a script's uncaught exception before evaluating the next script.
    /// The caller supplies the final script URL and the loader's muted-errors flag.
    /// A canceled error should not also be reported to the console. While the window is in
    /// error reporting mode (an `ErrorEvent` is being dispatched) nothing is dispatched and the
    /// error goes to the console.
    pub fn report_exception(
        &mut self,
        e: &crate::JsError,
        filename: &str,
        muted: bool,
    ) -> Result<bool, crate::JsError> {
        let value = self.last_throw.take().unwrap_or_else(JsValue::null);
        if !matches!(e, crate::JsError::Syntax(_) | crate::JsError::Thrown(_)) {
            return Ok(true);
        }
        let info = if muted {
            muted_info()
        } else {
            thrown_info(e, filename, value)
        };
        let Some(shared) = self.dom.clone() else {
            return Ok(true);
        };
        if !shared.events.enter_reporting() {
            return Ok(true);
        }
        self.ctx.insert_data(info);
        let event = HostEvent {
            kind: HostEventKind::Error,
            ..HostEvent::new("error", false, true)
        };
        let result = self.dispatch_event(events::HostTarget::Window, &event);
        self.ctx.remove_data::<Thrown>();
        shared.events.leave_reporting();
        result
    }
}
