//! `WebSocket`. The host owns the connection; script gets one owned notification per task and
//! names a connection only by the number the host gave it.
use boa_engine::{
    Context, JsArgs, JsResult, JsString, JsValue,
    object::builtins::{JsArray, JsArrayBuffer},
};

use super::{SourceError, bridge, events, illegal, navigation, text};
use crate::dom::{lazy, web};

const DELIVER: &str = "__lodeDeliverWebSocket";
/// One message, bytes.
pub const MAX_SOCKET_MESSAGE_BYTES: usize = 16 << 20;
/// Most bytes of a close reason.
const MAX_REASON_BYTES: usize = 123;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketData {
    Text(String),
    Binary(Vec<u8>),
}

impl SocketData {
    pub fn len(&self) -> usize {
        match self {
            SocketData::Text(t) => t.len(),
            SocketData::Binary(b) => b.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One notification. Nothing follows `Closed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketEvent {
    Open {
        protocol: String,
    },
    Message(SocketData),
    /// Bytes of sent messages that left `bufferedAmount`.
    Sent(usize),
    /// With an `error` event first unless it is `clean`.
    Closed {
        code: u16,
        reason: String,
        clean: bool,
    },
}

#[derive(Debug)]
pub struct SocketTask {
    pub id: u64,
    pub event: SocketEvent,
}

fn string(value: &str) -> JsValue {
    JsString::from(value).into()
}

fn number(value: &JsValue) -> JsResult<u64> {
    value
        .as_string()
        .and_then(|s| s.to_std_string_lossy().parse().ok())
        .ok_or_else(illegal)
}

/// `open(url, protocols)`: the id, the URL and the origin that messages show.
fn open(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw = text(args.get_or_undefined(0), navigation::MAX_URL_BYTES, ctx)?;
    let protocols = text(args.get_or_undefined(1), 8 * 1024, ctx)?;
    let s = events::shared_of(ctx)?;
    let invalid = || s.exc("SyntaxError", "Invalid WebSocket URL");
    let mut url = navigation::request_url(&s, &raw).map_err(|_| invalid())?;
    let scheme = match url.scheme() {
        "http" => "ws",
        "https" => "wss",
        "ws" => "ws",
        "wss" => "wss",
        _ => return Err(invalid()),
    };
    url.set_scheme(scheme).map_err(|()| invalid())?;
    if url.fragment().is_some() {
        return Err(invalid());
    }
    let source = navigation::document_url(&s).ok_or_else(illegal)?;
    let (href, origin) = (
        string(url.as_str()),
        string(&url.origin().ascii_serialization()),
    );
    let protocols = protocols
        .split(',')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    let id = (bridge(ctx)?.host)
        .open_socket(&source, url, protocols)
        .map_err(|why| match why {
            SourceError::Quota => s.exc("QuotaExceededError", "WebSocket limit"),
            SourceError::Unavailable => s.exc("NotSupportedError", "WebSocket unavailable"),
        })?;
    Ok(JsArray::from_iter([string(&id.to_string()), href, origin], ctx).into())
}

/// `send(id, text or buffer, open)`: its length in bytes. A socket that is no longer open only
/// counts them.
fn send(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = number(args.get_or_undefined(0))?;
    let data = args.get_or_undefined(1);
    let data = match data.as_string() {
        // One UTF-16 unit is at most three bytes; the host refuses what is still too long.
        Some(s) if s.len() <= MAX_SOCKET_MESSAGE_BYTES => {
            Some(SocketData::Text(s.to_std_string_lossy()))
        }
        Some(_) => None,
        None => web::bytes_up_to(data, MAX_SOCKET_MESSAGE_BYTES, ctx)?.map(SocketData::Binary),
    };
    let host = bridge(ctx)?.host.clone();
    let open = args.get_or_undefined(2).to_boolean();
    let Some(data) = data else {
        // A full buffer ends the connection.
        if open {
            host.fail_socket(id);
        }
        return Ok(MAX_SOCKET_MESSAGE_BYTES.into());
    };
    let len = data.len();
    if open {
        host.send_socket(id, data);
    }
    Ok(len.into())
}

/// `close(id, code or undefined, reason, live)`: whether the reason is short enough.
fn close(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = number(args.get_or_undefined(0))?;
    let Some(reason) = (args.get_or_undefined(2).as_string())
        .filter(|s| s.len() <= MAX_REASON_BYTES)
        .map(|s| s.to_std_string_lossy())
        .filter(|s| s.len() <= MAX_REASON_BYTES)
    else {
        return Ok(false.into());
    };
    let host = bridge(ctx)?.host.clone();
    if !args.get_or_undefined(3).to_boolean() {
        // It is closing already.
        return Ok(true.into());
    }
    let code = args.get_or_undefined(1);
    let code = (!code.is_undefined())
        .then(|| code.to_u32(ctx))
        .transpose()?;
    host.close_socket(id, code.map(|c| (c as u16, reason)));
    Ok(true.into())
}

fn fail(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = number(args.get_or_undefined(0))?;
    bridge(ctx)?.host.fail_socket(id);
    Ok(JsValue::undefined())
}

fn take(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(task) = bridge(ctx)?.socket_task.borrow_mut().take() else {
        return Ok(JsValue::undefined());
    };
    let id = string(&task.id.to_string());
    let args = match task.event {
        SocketEvent::Open { protocol } => vec![id, string("open"), string(&protocol)],
        SocketEvent::Message(SocketData::Text(text)) => {
            vec![id, string("message"), string(&text)]
        }
        SocketEvent::Message(SocketData::Binary(bytes)) => {
            let buffer = JsArrayBuffer::from_bytes(&bytes, ctx)?;
            vec![id, string("message"), buffer.into()]
        }
        SocketEvent::Sent(n) => vec![id, string("sent"), n.into()],
        SocketEvent::Closed {
            code,
            reason,
            clean,
        } => vec![
            id,
            string("closed"),
            code.into(),
            string(&reason),
            clean.into(),
        ],
    };
    Ok(JsArray::from_iter(args, ctx).into())
}

pub(in crate::dom) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("web_socket.js"),
    hooks: &[
        open,
        send,
        close,
        fail,
        take,
        crate::dom::event_handlers::target_handler,
        web::blob_bytes,
    ],
};

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let messages = ctx
        .get_data::<crate::dom::workers::Messages>()
        .ok_or_else(illegal)?
        .0
        .clone();
    let global = ctx.global_object();
    let ensure = lazy::Lazy::of(ctx)?.defer_with(
        ctx,
        &BINDING,
        &[(&global, "WebSocket", lazy::HIDDEN)],
        Some(messages.into()),
    )?;
    lazy::delivery(ctx, DELIVER, ensure)
}

impl crate::Loop<'_> {
    /// Deliver one WebSocket notification under a normal task's time and job limits.
    pub fn deliver_socket(
        &mut self,
        task: SocketTask,
    ) -> Result<crate::TaskReport, crate::QueueError> {
        let Some(task) = crate::dom::workers::socket_event(&self.js_mut().ctx, task) else {
            return Ok(crate::TaskReport::idle());
        };
        if let Some(b) = self.js_mut().ctx.get_data::<super::Bridge>() {
            *b.socket_task.borrow_mut() = Some(task);
        }
        let report = self.run_script_now("__lodeDeliverWebSocket()");
        if let Some(b) = self.js_mut().ctx.get_data::<super::Bridge>() {
            b.socket_task.borrow_mut().take();
        }
        report
    }
}
