//! Privileged operations are native capabilities. No property of a JS Event
//! (including isTrusted) is consulted when deciding whether to call the host.
use super::{HostEvent, HostEventKind, events::shared_of, this_element, wrap_opt};
use boa_engine::{Context, JsResult, JsString, JsValue};
use lode_dom::Layer;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Query(String),
    FindInPage,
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
    Unavailable,
    Timeout,
    Cancel,
    Files(Vec<PickedFile>),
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
// Grant once per physical gesture. Compatibility mousedown and click must
// never refresh a grant consumed by an earlier pointerdown handler.
pub(crate) fn trusted_dispatch(ctx: &Context, e: &HostEvent) {
    if let Some(h) = ctx.get_data::<Access>()
        && match e.kind {
            HostEventKind::Pointer => e.type_ == "pointerdown" && e.button == 0,
            HostEventKind::Keyboard => {
                e.type_ == "keydown" && e.key != "Escape" && !e.ctrl && !e.alt && !e.meta
            }
            _ => false,
        }
    {
        h.activated.set(true);
        h.input.set(Some(Instant::now()));
    }
}
fn active(a: &Access) -> bool {
    a.input
        .get()
        .is_some_and(|at| at.elapsed() < Duration::from_secs(5))
}
pub(super) fn activate(ctx: &Context) -> bool {
    ctx.get_data::<Access>().is_some_and(|a| {
        let fresh = active(a);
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
        "active" => Ok(ctx.get_data::<Access>().is_some_and(active).into()),
        "ever" => Ok(ctx
            .get_data::<Access>()
            .is_some_and(|h| h.activated.get())
            .into()),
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
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    super::platform::factory(ctx, include_str!("permissions.js"), &[permission])?;
    Ok(())
}
