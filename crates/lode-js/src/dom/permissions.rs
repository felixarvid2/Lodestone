//! Privileged operations are native capabilities. No property of a JS Event
//! (including isTrusted) is consulted when deciding whether to call the host.
use super::{HostEvent, HostEventKind, events::shared_of, this_element, wrap_opt};
use boa_engine::{Context, JsObject, JsResult, JsString, JsValue};
use lode_dom::Layer;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Query(String),
    FindInPage,
    AriaNotify {
        text: String,
        high: bool,
    },
    Gamepads,
    GamepadPulse {
        index: u8,
        duration_ms: u16,
        strong: u16,
        weak: u16,
    },
    SpeechVoices,
    Speak {
        text: String,
        lang: String,
        voice: String,
        rate_milli: u16,
        pitch_milli: u16,
        volume_milli: u16,
    },
    SpeechCancel,
    SpeechPause,
    SpeechResume,
    ReadClipboard,
    WriteClipboard(String),
    WriteClipboardPng(Vec<u8>),
    Fullscreen,
    LeaveFullscreen,
    PointerLock,
    LeavePointerLock,
    RequestNotifications,
    /// Cancel keeps this document. Every other answer allows departure.
    BeforeUnload,
    ShowNotification {
        id: u32,
        title: String,
        body: String,
        tag: String,
    },
    CloseNotification(u32),
    Position {
        high_accuracy: bool,
        timeout_ms: u32,
        maximum_age_ms: u32,
    },
    CanShare {
        title: String,
        text: String,
        url: String,
    },
    Share {
        title: String,
        text: String,
        url: String,
    },
    Vibrate(Vec<u32>),
    Picker {
        kind: String,
        accept: String,
        multiple: bool,
        directory: bool,
    },
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Decision {
    #[default]
    Deny,
    Prompt,
    Grant,
    Text(String),
    ClipboardPng(Vec<u8>),
    /// Fixed point degrees (10^-7) and a radius in millimetres.
    Location {
        latitude_e7: i32,
        longitude_e7: i32,
        accuracy_mm: u32,
    },
    Gamepads(Vec<GamepadSnapshot>),
    Voices(Vec<SpeechVoice>),
    Unavailable,
    Timeout,
    Cancel,
    Files(Vec<PickedFile>),
}
/// Host input only. Values are fixed-point thousandths. button_press means
/// this document received a real button press since the previous sample.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct GamepadSnapshot {
    pub index: u8,
    pub id: String,
    pub standard: bool,
    pub timestamp_ms: u64,
    pub axes: Vec<i16>,
    pub buttons: Vec<u16>,
    pub button_press: bool,
    pub vibration: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeechVoice {
    pub name: String,
    pub lang: String,
    pub uri: String,
    pub local: bool,
    pub default: bool,
}
/// Bytes supplied explicitly by an embedder. No paths or native handles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickedFile {
    pub name: String,
    pub content_type: String,
    pub last_modified: i64,
    pub bytes: Vec<u8>,
}
struct Access {
    request: Box<dyn Fn(Request) -> Decision>,
    fullscreen: bool,
    activated: Cell<bool>,
    input: Cell<Option<Instant>>,
    remaining: Cell<usize>,
}
impl crate::JsContext {
    pub fn set_permission_handler(
        &mut self,
        fullscreen: bool,
        request: impl Fn(Request) -> Decision + 'static,
    ) {
        self.ctx.insert_data(Access {
            request: Box::new(request),
            fullscreen,
            input: Cell::new(None),
            activated: Cell::new(false),
            remaining: Cell::new(128),
        });
    }
}
/// The window tree that tracks activation across this context's frames, when the host has
/// one (see `WindowsHost::notify_activation`). Without it activation is local to the context.
fn tree(ctx: &Context) -> Option<std::rc::Rc<dyn super::windows::WindowsHost>> {
    shared_of(ctx)
        .ok()
        .and_then(|s| super::windows::host_of(&s))
}
// Grant once per physical gesture. Compatibility mousedown and click must
// never refresh a grant consumed by an earlier pointerdown handler.
pub(crate) fn trusted_dispatch(ctx: &Context, e: &HostEvent) {
    if let Some(h) = ctx.get_data::<Access>()
        && match e.kind {
            // HTML's activation-triggering input events: `pointerdown` for a mouse, `pointerup`
            // for touch (so starting a scroll or swipe is not a gesture), and `keydown` other
            // than Escape and shortcuts. An autorepeated key is not a new gesture.
            HostEventKind::Pointer => {
                e.button == 0
                    && if e.touch_pointer.is_some() {
                        e.type_ == "pointerup"
                    } else {
                        e.type_ == "pointerdown"
                    }
            }
            HostEventKind::Keyboard => {
                e.type_ == "keydown"
                    && !e.repeat
                    && e.key != "Escape"
                    && !e.ctrl
                    && !e.alt
                    && !e.meta
            }
            _ => false,
        }
        && !tree(ctx).is_some_and(|t| t.notify_activation())
    {
        h.activated.set(true);
        h.input.set(Some(Instant::now()));
    }
}
fn local_active(a: &Access) -> bool {
    a.input
        .get()
        .is_some_and(|at| at.elapsed() < Duration::from_secs(5))
}
/// (transient, sticky) activation of this context's window. No handler means none.
pub(super) fn activation(ctx: &Context) -> (bool, bool) {
    let Some(a) = ctx.get_data::<Access>() else {
        return (false, false);
    };
    tree(ctx)
        .and_then(|t| t.activation())
        .unwrap_or_else(|| (local_active(a), a.activated.get()))
}
/// Consumes transient activation (in the whole window tree when the host tracks it) and
/// returns whether there was any. No handler means none.
pub(super) fn activate(ctx: &Context) -> bool {
    if ctx.get_data::<Access>().is_none() {
        return false;
    }
    if let Some(fresh) = tree(ctx).and_then(|t| t.consume_activation()) {
        return fresh;
    }
    ctx.get_data::<Access>().is_some_and(|a| {
        let fresh = local_active(a);
        a.input.set(None);
        fresh
    })
}
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
fn png(bytes: &[u8]) -> bool {
    bytes.len() <= 1048576 && bytes.starts_with(PNG)
}
pub(super) fn request(ctx: &Context, r: Request) -> Decision {
    let Some(h) = ctx.get_data::<Access>() else {
        return Decision::Deny;
    };
    if !matches!(
        r,
        Request::LeaveFullscreen | Request::LeavePointerLock | Request::CloseNotification(_)
    ) {
        if h.remaining.get() == 0 {
            return Decision::Deny;
        }
        h.remaining.set(h.remaining.get() - 1);
    }
    (h.request)(r)
}
fn permission(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let string = |i: usize| {
        args.get(i)
            .and_then(JsValue::as_string)
            .map(|s| s.to_std_string_escaped())
            .unwrap_or_default()
    };
    let enabled = ctx.get_data::<Access>().is_some_and(|h| h.fullscreen);
    match string(0).as_str() {
        "deprecatedExecCommand" => {
            super::reporting::deprecated_exec(ctx);
            Ok(JsValue::undefined())
        }
        "active" => Ok(activation(ctx).0.into()),
        "ever" => Ok(activation(ctx).1.into()),
        "enabled" => Ok(enabled.into()),
        "query" => {
            let name = string(1);
            let state = match request(ctx, Request::Query(name)) {
                Decision::Grant => "granted",
                Decision::Prompt => "prompt",
                _ => "denied",
            };
            Ok(JsString::from(state).into())
        }
        "read" | "item" => Ok(match request(ctx, Request::ReadClipboard) {
            Decision::Text(v) if v.len() <= 65536 => JsString::from(v).into(),
            Decision::ClipboardPng(bytes) if string(0) == "item" && png(&bytes) => {
                boa_engine::object::builtins::JsUint8Array::from_iter(bytes, ctx)?.into()
            }
            _ => JsValue::null(),
        }),
        "write" => {
            if !activate(ctx) {
                return Ok(false.into());
            }
            let text = string(1);
            Ok((text.len() <= 65536
                && request(ctx, Request::WriteClipboard(text)) == Decision::Grant)
                .into())
        }
        "png" => {
            if !activate(ctx) {
                return Ok(false.into());
            }
            let Some(v) = args.get(1) else {
                return Ok(false.into());
            };
            let bytes = super::web::byte_source(v, ctx)?;
            Ok(
                (png(&bytes) && request(ctx, Request::WriteClipboardPng(bytes)) == Decision::Grant)
                    .into(),
            )
        }
        "enter" => {
            let Some(v) = args.get(1) else {
                return Ok(false.into());
            };
            let (id, s) = this_element(v)?;
            if !enabled || !activate(ctx) {
                return Ok(false.into());
            }
            {
                let d = s.doc()?;
                if !d.is_inclusive_ancestor(d.root(), id)
                    || d.layer(id).is_some()
                    || d.is_element(id, "dialog")
                    || !d.top_layer().is_empty()
                {
                    return Ok(false.into());
                }
            }
            if request(ctx, Request::Fullscreen) != Decision::Grant {
                return Ok(false.into());
            }
            let ok = s.doc_mut()?.set_layer(id, Some(Layer::Fullscreen));
            Ok(ok.into())
        }
        "current" | "leave" => {
            let s = shared_of(ctx)?;
            let id = s
                .doc()?
                .top_layer()
                .iter()
                .find(|p| p.1 == Layer::Fullscreen)
                .map(|p| p.0);
            if string(0) == "leave"
                && let Some(n) = id
            {
                s.doc_mut()?.set_layer(n, None);
                request(ctx, Request::LeaveFullscreen);
            }
            wrap_opt(&s, id)
        }
        _ => Ok(false.into()),
    }
}
pub(super) static BINDING: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("permissions.js"),
    hooks: &[permission, super::web::blob_bytes],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    element: &JsObject,
    editing: JsValue,
    ranges: JsObject,
) -> JsResult<()> {
    use super::{
        illegal,
        lazy::{HIDDEN, METHOD, PERMANENT},
    };
    use boa_engine::{
        js_string,
        object::{IntegrityLevel, builtins::JsArray},
    };

    let global = ctx.global_object();
    let nav = global
        .get(js_string!("navigator"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let doc = global
        .get(js_string!("document"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let ops = JsArray::from_iter([editing, ranges.into()], ctx);
    ops.set_prototype_of(None, ctx)?;
    ops.set_integrity_level(IntegrityLevel::Frozen, ctx)?;
    lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&global, "PermissionStatus", HIDDEN),
            (&global, "Permissions", HIDDEN),
            (&nav, "permissions", PERMANENT),
            (&global, "UserActivation", HIDDEN),
            (&nav, "userActivation", PERMANENT),
            (&global, "ClipboardItem", HIDDEN),
            (&global, "Clipboard", HIDDEN),
            (&nav, "clipboard", PERMANENT),
            (&doc, "execCommand", METHOD),
            (&doc, "fullscreenEnabled", PERMANENT),
            (&doc, "fullscreenElement", PERMANENT),
            (element, "requestFullscreen", METHOD),
            (&doc, "exitFullscreen", METHOD),
        ],
        Some(ops.into()),
    )?;
    Ok(())
}
