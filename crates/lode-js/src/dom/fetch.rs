//! Fetch bindings for a host-supplied network context. Only owned data
//! crosses the worker boundary. Promise functions stay rooted in the realm,
//! and a completion runs as a normal bounded event-loop task.

mod abort;
mod event_source;
mod web_socket;
pub(super) use event_source::BINDING as EVENT_SOURCE;
pub(super) use web_socket::BINDING as WEB_SOCKET;
pub use web_socket::{MAX_SOCKET_MESSAGE_BYTES, SocketData, SocketEvent, SocketTask};
mod controls;
mod form_body;
pub(crate) mod form_files;
mod form_read;
use abort::Signals;
pub(super) use abort::{listener_signal, watch_signal};
pub use form_body::{
    FormPart, MAX_FORM_PARTS, MAX_REQUEST_BODY_BYTES, encode_form_data,
    encode_form_data_with_boundary,
};
pub use form_files::{FormFiles, FormFilesError, SelectedFile};

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsValue, NativeFunction,
    builtins::promise::ResolvingFunctions,
    js_string,
    object::{ConstructorBuilder, builtins::JsPromise},
    property::{Attribute, PropertyKey},
};
use boa_gc::{Finalize, Trace};
use lode_dom::Document;
use url::Url;

use super::{Builder, events, getter, illegal, interfaces, method, navigation, type_error};

const MAX_HEADER_PAIRS: usize = 128;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
const DELIVER: &str = "__lodeDeliverFetch";
const DELIVER_PROGRESS: &str = "__lodeDeliverFetchProgress";
type Fields = Vec<(String, String)>;

/// What a worker's page fetches for the worker itself, not for its script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerScript {
    /// The script of `new Worker(url)`: CSP `worker-src`.
    Main,
    /// A script of `importScripts(url)`: CSP `script-src`.
    Import,
    /// The font of a `FontFace`: CSP `font-src`.
    Font,
}

/// The host's checks of a request, as functions that a worker's own thread can call.
#[derive(Clone, Copy, Debug)]
pub struct Guards {
    /// See [`FetchHost::normalize_local`].
    pub normalize_local: fn(&mut Request) -> Result<(), Failure>,
    /// See [`FetchHost::normalize`].
    pub normalize: fn(&mut Request) -> Result<(), Failure>,
    /// See [`FetchHost::safelisted`].
    pub safelisted: fn(&Request) -> bool,
}

/// Fetch's redirect mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RedirectMode {
    #[default]
    Follow,
    /// The first redirect fails the request.
    Error,
    /// The first redirect ends it, with a response of kind `opaqueredirect` that shows neither
    /// status nor headers.
    Manual,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub url: Url,
    pub method: String,
    pub headers: Fields,
    pub body: Option<Vec<u8>>,
    pub mode: String,
    pub credentials: String,
    /// The `referrerPolicy` option: a policy's name, or empty for the document's own.
    pub referrer_policy: String,
    /// Fetch's "use-CORS-preflight flag", set from XMLHttpRequest's upload listener flag: the
    /// host sends a CORS preflight before a cross-origin request even when its method and
    /// headers are safelisted, so no byte of the body reaches a server that did not opt in.
    /// Only the private XHR path sets it; a page's `Request` never carries it.
    pub use_cors_preflight: bool,
    /// What the host does with a redirect. Only a script's fetch asks for another mode than
    /// [`RedirectMode::Follow`].
    pub redirect: RedirectMode,
    /// Whether the host may report [`FetchProgress`] for this request (XMLHttpRequest only).
    pub progress: bool,
    /// The worker script or font this request loads. The host answers only with a successful
    /// response, a script's only of a JavaScript type. Its bytes never reach page script: they
    /// are there even when the response is opaque. No page's request carries it.
    pub script: Option<WorkerScript>,
}

#[derive(Debug)]
pub struct Response {
    pub url: String,
    pub status: u16,
    pub kind: &'static str,
    pub redirected: bool,
    pub headers: Fields,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Network,
    Aborted,
}

#[derive(Debug)]
pub struct Completion {
    pub id: u64,
    pub result: Result<Response, Failure>,
    /// The Resource Timing record of a network response, filtered by the host's timing allow
    /// check over every hop. `None` records only the start and end.
    pub timing: Option<super::ResourceTiming>,
}

/// A progress notification for a request started with [`Request::progress`]. A host sends
/// them only for a response that passed every hop's checks (CORS, CSP, embedder policy and the
/// header filter), in this order: [`Progress::Upload`] (requests with a body), then
/// [`Progress::Head`], then at most a bounded number of [`Progress::Body`], all before the
/// request's [`Completion`]. A failed request gets none, so script learns no size or timing of a
/// response it may not read.
#[derive(Debug)]
pub enum Progress {
    /// The request body was transmitted (the final response passed its checks).
    Upload,
    /// The filtered status, headers and URL of the final response; its body is empty.
    Head(Response),
    /// Body bytes received so far, never the final count (the completion reports that).
    Body(u64),
}

#[derive(Debug)]
pub struct FetchProgress {
    pub id: u64,
    pub event: Progress,
}

/// One EventSource task. The host retains the response reader and owns
/// reconnection, including the last committed id. No worker holds JS handles.
#[derive(Debug, PartialEq, Eq)]
pub enum SourceEvent {
    Open {
        origin: String,
    },
    Message {
        kind: String,
        data: String,
        last_event_id: String,
    },
    Reconnecting,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceError {
    Unavailable,
    Quota,
}

#[derive(Debug)]
pub struct SourceTask {
    pub id: u64,
    pub event: SourceEvent,
}

/// Why `URL.createObjectURL` failed: `SecurityError` or `QuotaExceededError` in script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectUrlError {
    /// No store, or a document that may not create `blob:` URLs (an opaque origin).
    Security,
    /// A cap of the store.
    Quota,
}

pub trait FetchHost {
    /// Construct a local Request or edit its headers. The result grants no
    /// permission to send. Hosts that do not distinguish the two stay strict.
    fn normalize_local(&self, request: &mut Request) -> Result<(), Failure> {
        self.normalize(request)
    }
    /// Apply transport guards before sending, including to a local Request.
    fn normalize(&self, request: &mut Request) -> Result<(), Failure>;
    /// Queue the request, returning an identifier unique in this realm.
    fn start(&self, doc: &Document, source: &Url, request: Request) -> Result<u64, Failure>;
    /// Open an EventSource from the calling document. The returned id shares
    /// Fetch's namespace and can be cancelled by `abort`, even during backoff.
    /// Hosts without incremental delivery refuse the operation.
    fn event_source(
        &self,
        _doc: &Document,
        _source: &Url,
        _url: Url,
        _with_credentials: bool,
    ) -> Result<u64, SourceError> {
        Err(SourceError::Unavailable)
    }
    fn abort(&self, id: u64);
    /// Open a WebSocket connection from the document at `source` to a `ws` or `wss` URL. A
    /// refusal, like any other failure, comes later as [`SocketEvent::Closed`]. The numbers are
    /// not those of requests. Hosts without WebSockets refuse the operation.
    fn open_socket(
        &self,
        _source: &Url,
        _url: Url,
        _protocols: Vec<String>,
    ) -> Result<u64, SourceError> {
        Err(SourceError::Unavailable)
    }
    /// Send a message on an open socket. One that the host cannot take ends the connection.
    fn send_socket(&self, _id: u64, _data: SocketData) {}
    /// Start the closing handshake, or give up a connection that is not open yet.
    fn close_socket(&self, _id: u64, _code: Option<(u16, String)>) {}
    /// End the connection as failed.
    fn fail_socket(&self, _id: u64) {}
    /// Keep the events of the socket until this is called with `false`: who gets them has to catch
    /// up first.
    fn hold_socket(&self, _id: u64, _on: bool) {}
    /// The same for an EventSource.
    fn hold_source(&self, _id: u64, _on: bool) {}
    /// The network host owns the CORS safelist. Unknown hosts use CORS.
    fn safelisted(&self, _request: &Request) -> bool {
        false
    }
    /// Register `bytes` of type `content_type` in the document's `blob:` URL store and return
    /// the new URL. The default has no store.
    fn create_object_url(
        &self,
        _bytes: Vec<u8>,
        _content_type: &str,
    ) -> Result<String, ObjectUrlError> {
        Err(ObjectUrlError::Security)
    }
    /// Revoke a URL of the document's store; anything else is ignored.
    fn revoke_object_url(&self, _url: &str) {}
}

/// The fetch host of this realm, if one is attached.
pub(crate) fn host_of(ctx: &Context) -> Option<Rc<dyn FetchHost>> {
    ctx.get_data::<Bridge>().map(|b| b.host.clone())
}

struct Bridge {
    host: Rc<dyn FetchHost>,
    signals: Signals,
    pending: RefCell<HashMap<u64, (Option<JsObject>, ResolvingFunctions)>>,
    keepalive: RefCell<HashMap<u64, usize>>,
    ready: RefCell<Option<Completion>>,
    /// The private progress sink of each XHR request, removed at its completion or abort.
    progress: RefCell<HashMap<u64, JsObject>>,
    progress_ready: RefCell<Option<FetchProgress>>,
    source_task: RefCell<Option<SourceTask>>,
    socket_task: RefCell<Option<SocketTask>>,
    headers: JsObject,
    request: JsObject,
    response: JsObject,
}

fn bridge<'c>(ctx: &'c Context<'_>) -> JsResult<&'c Bridge> {
    ctx.get_data::<Bridge>().ok_or_else(illegal)
}

#[derive(Trace, Finalize, JsData)]
struct Headers(#[unsafe_ignore_trace] Fields);

#[derive(Trace, Finalize, JsData)]
struct RequestObject {
    #[unsafe_ignore_trace]
    data: Request,
    signal: JsObject,
    headers: JsObject,
}

#[derive(Trace, Finalize, JsData)]
struct ResponseObject {
    #[unsafe_ignore_trace]
    data: Response,
    #[unsafe_ignore_trace]
    body: RefCell<Option<Vec<u8>>>,
    headers: JsObject,
}

fn text(v: &JsValue, max: usize, ctx: &mut Context) -> JsResult<String> {
    let v = v.to_string(ctx)?;
    if v.len() <= max {
        let s = v.to_std_string_lossy();
        if s.len() <= max {
            return Ok(s);
        }
    }
    Err(type_error("fetch argument exceeds the size limit"))
}

fn fields(v: &JsValue, ctx: &mut Context) -> JsResult<Fields> {
    let o = v.as_object().ok_or_else(|| type_error("invalid headers"))?;
    if let Some(h) = o.downcast_ref::<Headers>() {
        return Ok(h.0.clone());
    }
    let mut left = MAX_HEADER_BYTES;
    let mut result = Vec::new();
    let mut append = |k: &JsValue, v: &JsValue, ctx: &mut Context| -> JsResult<()> {
        let name = text(k, left, ctx)?;
        left -= name.len();
        let value = text(v, left, ctx)?;
        left -= value.len();
        result.push((name, value));
        Ok(())
    };
    if o.is_array() {
        let len = o.get(js_string!("length"), ctx)?.to_u32(ctx)?;
        if len as usize > MAX_HEADER_PAIRS {
            return Err(type_error("too many headers"));
        }
        for i in 0..len {
            let pair = o
                .get(i, ctx)?
                .as_object()
                .filter(|o| o.is_array())
                .ok_or_else(|| type_error("expected a header pair"))?;
            if pair.get(js_string!("length"), ctx)?.to_u32(ctx)? != 2 {
                return Err(type_error("expected two entries in a header pair"));
            }
            append(&pair.get(0, ctx)?, &pair.get(1, ctx)?, ctx)?;
        }
    } else {
        if !o.is_ordinary()
            || o.element_indices(MAX_HEADER_PAIRS + 1, ctx)?.len() > MAX_HEADER_PAIRS
        {
            return Err(type_error("expected a bounded header record"));
        }
        let keys = o.own_property_keys(ctx)?;
        if keys.len() > MAX_HEADER_PAIRS {
            return Err(type_error("too many headers"));
        }
        for key in keys {
            if matches!(key, PropertyKey::Symbol(_))
                || !o
                    .get_own_property(key.clone(), ctx)?
                    .is_some_and(|p| p.enumerable() == Some(true))
            {
                continue;
            }
            let name = match &key {
                PropertyKey::String(s) => s.clone(),
                _ => JsString::from(key.to_string()),
            };
            append(&name.into(), &o.get(key, ctx)?, ctx)?;
        }
    }
    Ok(result)
}

enum Purpose {
    Local,
    XhrOpen,
    Send,
}

fn parse(
    args: &[JsValue],
    ctx: &mut Context,
    purpose: Purpose,
) -> JsResult<(Request, Option<JsObject>)> {
    let input = args
        .first()
        .ok_or_else(|| type_error("fetch requires a URL or Request"))?;
    let copied = input.as_object().and_then(|o| {
        o.downcast_ref::<RequestObject>()
            .map(|r| (r.data.clone(), r.signal.clone()))
    });
    let mut signal = None;
    let mut req = match copied {
        Some((req, s)) => {
            signal = Some(s);
            req
        }
        None => {
            let raw = text(input, navigation::MAX_URL_BYTES, ctx)?;
            let s = events::shared_of(ctx)?;
            // XHR.open reports the parser's DOMException. Fetch and the
            // public Request constructor report TypeError for an invalid URL.
            let url = navigation::request_url(&s, &raw).map_err(|error| {
                if matches!(purpose, Purpose::XhrOpen) {
                    error
                } else {
                    type_error("invalid request URL")
                }
            })?;
            Request {
                url,
                method: "GET".into(),
                headers: vec![],
                body: None,
                mode: "cors".into(),
                credentials: "same-origin".into(),
                referrer_policy: String::new(),
                use_cors_preflight: false,
                redirect: RedirectMode::Follow,
                progress: false,
                script: None,
            }
        }
    };
    // A copied `Request` keeps its own flags only through the private XHR path in `start`.
    req.use_cors_preflight = false;
    req.progress = false;
    if let Some(init) = args.get(1).filter(|v| !v.is_null_or_undefined()) {
        let init = init
            .as_object()
            .ok_or_else(|| type_error("invalid request options"))?;
        for (name, slot) in [
            ("method", &mut req.method),
            ("mode", &mut req.mode),
            ("credentials", &mut req.credentials),
            ("referrerPolicy", &mut req.referrer_policy),
        ] {
            let value = init.get(JsString::from(name), ctx)?;
            if !value.is_undefined() {
                *slot = text(&value, 64, ctx)?;
            }
        }
        let headers = init.get(js_string!("headers"), ctx)?;
        if !headers.is_undefined() {
            req.headers = fields(&headers, ctx)?;
        }
        let option = init.get(js_string!("signal"), ctx)?;
        if option.is_null() {
            signal = None;
        } else if !option.is_undefined() {
            signal = Some(
                option
                    .as_object()
                    .ok_or_else(|| type_error("expected an AbortSignal"))?,
            );
        }
        let body = init.get(js_string!("body"), ctx)?;
        if !body.is_null_or_undefined() {
            req.body = Some(if body.is_string() {
                text(&body, MAX_BODY_BYTES, ctx)?.into_bytes()
            } else {
                super::web::byte_source(&body, ctx)?
            });
        }
    }
    let bridge = bridge(ctx)?;
    match purpose {
        Purpose::Local => bridge.host.normalize_local(&mut req),
        Purpose::Send | Purpose::XhrOpen => bridge.host.normalize(&mut req),
    }
    .map_err(|_| type_error("invalid request"))?;
    Ok((req, signal))
}

fn headers(ctx: &Context, fields: &Fields) -> JsResult<JsObject> {
    Ok(JsObject::from_proto_and_data(
        bridge(ctx)?.headers.clone(),
        Headers(fields.clone()),
    ))
}

fn construct(new_target: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if new_target.is_undefined() {
        return Err(type_error("Request requires new"));
    }
    // Only the private RawRequest constructor receives this third argument.
    let purpose = match args.get(2).and_then(JsValue::as_string) {
        Some(s) if s == js_string!("local") => Purpose::Local,
        Some(s) if s == js_string!("xhr") => Purpose::XhrOpen,
        _ => Purpose::Send,
    };
    let (data, signal) = parse(args, ctx, purpose)?;
    let signal = Signals::create(ctx, signal)?;
    let headers = headers(ctx, &data.headers)?;
    Ok(JsObject::from_proto_and_data(
        bridge(ctx)?.request.clone(),
        RequestObject {
            data,
            signal,
            headers,
        },
    )
    .into())
}

fn request_members(b: &mut Builder<'_>) {
    macro_rules! field {
        ($name:literal,$get:expr) => {
            getter(b, $name, |this, _, _| {
                let o = this.as_object().ok_or_else(illegal)?;
                let r = o.downcast_ref::<RequestObject>().ok_or_else(illegal)?;
                Ok(($get)(&r))
            });
        };
    }
    field!("url", |r: &RequestObject| JsString::from(
        r.data.url.as_str()
    )
    .into());
    field!("method", |r: &RequestObject| JsString::from(
        r.data.method.as_str()
    )
    .into());
    field!("mode", |r: &RequestObject| JsString::from(
        r.data.mode.as_str()
    )
    .into());
    field!("credentials", |r: &RequestObject| JsString::from(
        r.data.credentials.as_str()
    )
    .into());
    field!("referrerPolicy", |r: &RequestObject| JsString::from(
        r.data.referrer_policy.as_str()
    )
    .into());
    field!("headers", |r: &RequestObject| r.headers.clone().into());
    field!("signal", |r: &RequestObject| r.signal.clone().into());
}

fn response_members(b: &mut Builder<'_>) {
    // Only the native, filtered response passes through this prototype.
    // Promise resolution must not consult an inherited page thenable.
    getter(b, "then", |_, _, _| Ok(JsValue::undefined()));
    macro_rules! field {
        ($name:literal,$get:expr) => {
            getter(b, $name, |this, _, _| {
                let o = this.as_object().ok_or_else(illegal)?;
                let r = o.downcast_ref::<ResponseObject>().ok_or_else(illegal)?;
                Ok(($get)(&r))
            });
        };
    }
    field!("status", |r: &ResponseObject| (r.data.status as u32).into());
    field!("ok", |r: &ResponseObject| (200..=299)
        .contains(&r.data.status)
        .into());
    field!("type", |r: &ResponseObject| JsString::from(r.data.kind)
        .into());
    field!("url", |r: &ResponseObject| JsString::from(
        r.data.url.as_str()
    )
    .into());
    field!("redirected", |r: &ResponseObject| r.data.redirected.into());
    field!("headers", |r: &ResponseObject| r.headers.clone().into());
    // Only the private response factory calls this, after filtering on the worker.
    method(b, "takeBytes", 0, |this, _, ctx| {
        let o = this.as_object().ok_or_else(illegal)?;
        let r = o.downcast_ref::<ResponseObject>().ok_or_else(illegal)?;
        let bytes = r.body.borrow_mut().take().ok_or_else(illegal)?;
        let buffer = boa_engine::object::builtins::JsArrayBuffer::from_bytes(&bytes, ctx)?;
        Ok(buffer.into())
    });
}

fn header_members(b: &mut Builder<'_>) {
    method(b, "entries", 0, |this, _, ctx| {
        use boa_engine::object::builtins::JsArray;
        let o = this.as_object().ok_or_else(illegal)?;
        let h = o.downcast_ref::<Headers>().ok_or_else(illegal)?;
        let mut pairs = Vec::with_capacity(h.0.len());
        for (k, v) in &h.0 {
            let pair = JsArray::from_iter(
                [
                    JsValue::from(JsString::from(k.as_str())),
                    JsString::from(v.as_str()).into(),
                ],
                ctx,
            );
            pairs.push(pair.into());
        }
        Ok(JsArray::from_iter(pairs, ctx).into())
    });
}

fn start(args: &[JsValue], ctx: &mut Context, beacon: bool) -> JsResult<(u64, Option<JsObject>)> {
    // Always check the final bytes and edited headers, including on clones.
    let (mut request, signal) = parse(args, ctx, Purpose::Send)?;
    let keep = beacon || args.get(2).is_some_and(JsValue::to_boolean);
    // The internal XHR path passes its progress sink and upload listener flag after the
    // initiator flag; page script never reaches this function with its own arguments.
    let xhr = !beacon && args.get(3).is_some_and(JsValue::to_boolean);
    let sink = args.get(4).and_then(JsValue::as_callable).filter(|_| xhr);
    request.progress = sink.is_some();
    request.use_cors_preflight = xhr && args.get(5).is_some_and(JsValue::to_boolean);
    if !xhr && !beacon {
        request.redirect = match args.get(6).and_then(JsValue::as_number) {
            Some(1.0) => RedirectMode::Error,
            Some(2.0) => RedirectMode::Manual,
            _ => RedirectMode::Follow,
        };
    }
    if beacon && bridge(ctx)?.host.safelisted(&request) {
        request.mode = "no-cors".into();
        bridge(ctx)?
            .host
            .normalize(&mut request)
            .map_err(|_| type_error("Invalid beacon"))?;
    }
    let bytes = request.body.as_ref().map_or(0, Vec::len);
    if keep && bytes + bridge(ctx)?.keepalive.borrow().values().sum::<usize>() > 65536 {
        return Err(type_error("Keepalive byte limit"));
    }
    if let Some(s) = &signal {
        let reason = Signals::reason(s, ctx)?;
        if !reason.is_undefined() {
            return Err(boa_engine::JsError::from_opaque(reason));
        }
    }
    let s = events::shared_of(ctx)?;
    let source = navigation::document_url(&s).ok_or_else(illegal)?;
    let doc = s.doc()?;
    let url = request.url.clone();
    let bridge = bridge(ctx)?;
    bridge
        .host
        .start(&doc, &source, request)
        .map(|id| {
            if keep {
                bridge.keepalive.borrow_mut().insert(id, bytes);
            }
            if let Some(sink) = sink {
                bridge.progress.borrow_mut().insert(id, sink);
            }
            let initiator = if beacon {
                "beacon"
            } else if xhr {
                "xmlhttprequest"
            } else {
                "fetch"
            };
            super::timeline::start(ctx, id, &url, initiator);
            (id, signal)
        })
        .map_err(|_| type_error("network error"))
}

fn beacon(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    match start(args, ctx, true) {
        Ok(_) => Ok(true.into()),
        Err(e) if e.as_engine().is_some() => Err(e),
        Err(_) => Ok(false.into()),
    }
}
fn fetch(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    match start(args, ctx, false) {
        Ok((id, signal)) => {
            let (promise, functions) = JsPromise::new_pending(ctx);
            bridge(ctx)?
                .pending
                .borrow_mut()
                .insert(id, (signal, functions));
            Ok(promise.into())
        }
        Err(e) if e.as_engine().is_some() => Err(e),
        Err(e) => Ok(JsPromise::reject(e, ctx)?.into()),
    }
}

fn deliver(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let bridge = bridge(ctx)?;
    let Some(Completion { id, result, .. }) = bridge.ready.borrow_mut().take() else {
        return Ok(JsValue::undefined());
    };
    bridge.progress.borrow_mut().remove(&id);
    let Some((_, fns)) = bridge.pending.borrow_mut().remove(&id) else {
        return Ok(JsValue::undefined());
    };
    let (function, value) = match result {
        Ok(mut data) => {
            let headers = headers(ctx, &data.headers)?;
            let body = RefCell::new(Some(std::mem::take(&mut data.body)));
            let obj = JsObject::from_proto_and_data(
                bridge.response.clone(),
                ResponseObject {
                    data,
                    body,
                    headers,
                },
            );
            (fns.resolve, obj.into())
        }
        Err(reason) => {
            let error = match reason {
                Failure::Network => type_error("network error"),
                Failure::Aborted => events::shared_of(ctx)?.exc("AbortError", "request aborted"),
            };
            (fns.reject, error.into_opaque(ctx)?)
        }
    };
    function.call(&JsValue::undefined(), &[value], ctx)?;
    Ok(JsValue::undefined())
}

/// Hand one [`FetchProgress`] to the private sink of its request: `(kind, loaded, response)`,
/// where `response` is the filtered head for `"head"`. Requests without a sink (Fetch, aborted
/// or completed requests) ignore it.
fn deliver_progress(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let bridge = bridge(ctx)?;
    let Some(FetchProgress { id, event }) = bridge.progress_ready.borrow_mut().take() else {
        return Ok(JsValue::undefined());
    };
    let Some(sink) = bridge.progress.borrow().get(&id).cloned() else {
        return Ok(JsValue::undefined());
    };
    let args = match event {
        Progress::Upload => [js_string!("upload").into(), 0.into(), JsValue::undefined()],
        Progress::Body(loaded) => [
            js_string!("body").into(),
            // At most the 2 MiB response cap in practice; a double holds it exactly.
            (loaded as f64).into(),
            JsValue::undefined(),
        ],
        Progress::Head(mut data) => {
            data.body.clear();
            let headers = headers(ctx, &data.headers)?;
            let head = JsObject::from_proto_and_data(
                bridge.response.clone(),
                ResponseObject {
                    data,
                    body: RefCell::new(None),
                    headers,
                },
            );
            [js_string!("head").into(), 0.into(), head.into()]
        }
    };
    sink.call(&JsValue::undefined(), &args, ctx)?;
    Ok(JsValue::undefined())
}

pub(super) static TASKS: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("tasks.js"),
    hooks: &[crate::event_loop::scheduled, watch_signal],
};

pub(super) fn install_signals(ctx: &mut Context) -> JsResult<()> {
    use super::lazy::{self, HIDDEN, READ_ONLY};
    let signals = Signals::install(ctx)?;
    ctx.insert_data(signals);
    let global = ctx.global_object();
    let nav = super::prototype(ctx, "Navigator")?;
    let mut surface = vec![];
    if global.get(js_string!("setTimeout"), ctx)?.is_callable() {
        for name in ["TaskController", "TaskSignal", "Scheduler", "scheduler"] {
            surface.push((&global, name, HIDDEN));
        }
    }
    surface.extend([
        (&global, "Lock", HIDDEN),
        (&global, "LockManager", HIDDEN),
        (&nav, "locks", READ_ONLY),
    ]);
    let captured = lazy::capture(ctx, include_str!("fetch_capture.js"))?;
    lazy::Lazy::of(ctx)?.defer_with(ctx, &TASKS, &surface, Some(captured))?;
    Ok(())
}

/// Copy the native view range. Neither byte offsets nor species constructors
/// on the input object participate in the snapshot.
fn upload_bytes(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use boa_engine::object::builtins::JsUint8Array;
    let bytes = super::web::byte_source(a.first().ok_or_else(illegal)?, ctx)?;
    JsUint8Array::from_iter(bytes, ctx)?.buffer(ctx)
}

fn encode_parts(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use boa_engine::object::builtins::{JsArray, JsUint8Array};
    let fields = a[0].as_object().ok_or_else(illegal)?;
    let len = fields.get(js_string!("length"), ctx)?.to_u32(ctx)?;
    let limit = || type_error("Multipart limit");
    if len as usize > MAX_FORM_PARTS {
        return Err(limit());
    }
    let mut left = MAX_REQUEST_BODY_BYTES;
    let mut parts = Vec::new();
    for i in 0..len {
        let field = fields.get(i, ctx)?.as_object().ok_or_else(illegal)?;
        let name = text(&field.get(0u32, ctx)?, left, ctx)?;
        left -= name.len();
        let data = field.get(1u32, ctx)?;
        parts.push(if data.is_string() {
            let value = text(&data, left, ctx)?;
            left -= value.len();
            FormPart::Text { name, value }
        } else {
            let record = super::web::blob_bytes(&JsValue::undefined(), &[data, true.into()], ctx)?
                .as_object()
                .ok_or_else(illegal)?;
            let bytes = super::web::byte_source(&record.get(1u32, ctx)?, ctx)?;
            left = left.checked_sub(bytes.len()).ok_or_else(limit)?;
            let content_type = text(&record.get(2u32, ctx)?, left, ctx)?;
            left -= content_type.len();
            let filename = text(&record.get(3u32, ctx)?, left, ctx)?;
            left -= filename.len();
            FormPart::File {
                name,
                filename,
                content_type,
                bytes,
            }
        });
    }
    let (bytes, content_type) = encode_form_data(&parts).map_err(|_| limit())?;
    let buffer = JsUint8Array::from_iter(bytes, ctx)?.buffer(ctx)?;
    Ok(JsArray::from_iter([buffer, JsString::from(content_type).into()], ctx).into())
}

/// Script-visible metadata only. An XHR override is one MIME type. A
/// Content-Type field may contain several comma-separated values.
fn media_type(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use boa_engine::object::builtins::JsArray;
    let Some(input) = args
        .first()
        .and_then(JsValue::as_string)
        .filter(|s| s.len() <= MAX_HEADER_BYTES)
    else {
        return Ok(JsValue::null());
    };
    let input = input.to_std_string_lossy();
    let ty = if args.get(1).and_then(JsValue::as_boolean) == Some(true) {
        lode_mime::parse_mime_type(&input)
    } else {
        lode_mime::extract_mime_type(&input)
    };
    let Some(ty) = ty else {
        return Ok(JsValue::null());
    };
    let fields = [
        JsString::from(ty.to_string()).into(),
        JsString::from(ty.essence()).into(),
        ty.parameter("charset")
            .map_or_else(JsValue::undefined, |s| JsString::from(s).into()),
    ];
    Ok(JsArray::from_iter(fields, ctx).into())
}

pub(super) static API: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("fetch/api.js"),
    hooks: &[
        beacon,
        super::web::blob_bytes,
        encode_parts,
        upload_bytes,
        controls::snapshot,
        form_read::decode,
        media_type,
    ],
};

pub(super) static XHR: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("fetch/xhr.js"),
    hooks: &[
        super::event_handlers::target_handler,
        super::event_handlers::target_listened,
        super::markup::response_document,
    ],
};

/// The Cache API, in secure contexts.
pub(super) static CACHES: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("fetch/cache.js"),
    hooks: &[],
};

fn install(ctx: &mut Context, host: Rc<dyn FetchHost>) -> JsResult<()> {
    let headers = interfaces::define(ctx, "Headers", None, header_members)?.proto;
    let response = interfaces::define(ctx, "Response", None, response_members)?.proto;
    let mut builder = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(construct));
    builder.name("Request").length(1);
    request_members(&mut builder);
    let request = builder.build();
    ctx.register_global_property(
        js_string!("Request"),
        request.constructor(),
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )?;
    let signals = ctx.get_data::<Signals>().cloned().ok_or_else(illegal)?;
    ctx.insert_data(Bridge {
        host,
        signals,
        pending: RefCell::default(),
        keepalive: RefCell::default(),
        ready: RefCell::default(),
        progress: RefCell::default(),
        progress_ready: RefCell::default(),
        source_task: RefCell::default(),
        socket_task: RefCell::default(),
        headers,
        request: request.prototype(),
        response,
    });
    ctx.register_global_builtin_callable(
        js_string!("fetch"),
        1,
        NativeFunction::from_fn_ptr(fetch),
    )?;
    // Capture only trusted operations now. The private network constructor
    // and transport are never looked up on the global after attachment.
    use super::lazy::{self, HIDDEN, METHOD, READ_ONLY};
    let streams = ctx
        .get_data::<super::web::Streams>()
        .map(|s| s.0.clone())
        .ok_or_else(illegal)?;
    let controls = super::custom::form_controls(ctx)?;
    let capture = lazy::capture(ctx, include_str!("fetch/capture.js"))?;
    let original = capture.as_callable().ok_or_else(illegal)?.call(
        &JsValue::undefined(),
        &[streams.into(), controls.clone().into()],
        ctx,
    )?;
    let global = ctx.global_object();
    let nav = super::prototype(ctx, "Navigator")?;
    let lazy = lazy::Lazy::of(ctx)?;
    let ensure = lazy.defer_with(
        ctx,
        &API,
        &[
            (&nav, "sendBeacon", METHOD),
            (&global, "Headers", HIDDEN),
            (&global, "FormData", HIDDEN),
            (&global, "FormDataEvent", HIDDEN),
            (&global, "Request", HIDDEN),
            (&global, "Response", HIDDEN),
            (&global, "fetch", HIDDEN),
        ],
        Some(original),
    )?;
    controls
        .get(js_string!("connectFormData"), ctx)?
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[ensure.clone().into()], ctx)?;
    // A native submit can be the first consumer, even when the page has
    // removed all public Fetch properties. Keep the driver permanent.
    let submit = lazy::capture(ctx, include_str!("fetch_submit.js"))?
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[ensure.clone().into()], ctx)?;
    ctx.register_global_property(js_string!("__lodeSubmitData"), submit, Attribute::empty())?;
    if super::web::secure(ctx) {
        lazy.defer_with(
            ctx,
            &CACHES,
            &[
                (&global, "Cache", HIDDEN),
                (&global, "CacheStorage", HIDDEN),
                (&global, "caches", READ_ONLY),
            ],
            Some(ensure.clone().into()),
        )?;
    }
    lazy.defer_with(
        ctx,
        &XHR,
        &[
            (&global, "XMLHttpRequest", HIDDEN),
            (&global, "XMLHttpRequestEventTarget", HIDDEN),
            (&global, "XMLHttpRequestUpload", HIDDEN),
        ],
        Some(ensure.into()),
    )?;
    event_source::install(ctx)?;
    web_socket::install(ctx)?;
    let entry = NativeFunction::from_fn_ptr(deliver).to_js_function(ctx.realm());
    ctx.register_global_property(js_string!(DELIVER), entry, Attribute::NON_ENUMERABLE)?;
    let entry = NativeFunction::from_fn_ptr(deliver_progress).to_js_function(ctx.realm());
    ctx.register_global_property(
        js_string!(DELIVER_PROGRESS),
        entry,
        Attribute::NON_ENUMERABLE,
    )?;
    Ok(())
}

impl crate::JsCtx<'_> {
    pub fn attach_fetch(&mut self, host: Rc<dyn FetchHost>) -> Result<(), crate::JsError> {
        if self.dom.is_none() || self.ctx.get_data::<Bridge>().is_some() {
            return Err(crate::JsError::Thrown(
                "fetch requires a fresh document".into(),
            ));
        }
        install(&mut self.ctx, host).map_err(crate::convert_error)
    }
}

impl crate::Loop<'_> {
    /// Complete a single host request under the same deadline, task and
    /// microtask accounting as a timer. No response bytes enter source code.
    pub fn deliver_fetch(
        &mut self,
        completion: Completion,
    ) -> Result<crate::TaskReport, crate::QueueError> {
        let Some(mut completion) = super::workers::fetched(&self.js_mut().ctx, completion) else {
            return Ok(crate::TaskReport::idle());
        };
        super::timeline::fetched(&self.js_mut().ctx, &mut completion);
        if let Some(bridge) = self.js_mut().ctx.get_data::<Bridge>() {
            bridge.keepalive.borrow_mut().remove(&completion.id);
            *bridge.ready.borrow_mut() = Some(completion);
        }
        self.run_script_now("__lodeDeliverFetch()")
    }

    /// Deliver one progress notification of an XHR request as a task, under the same deadline
    /// and accounting as [`Self::deliver_fetch`]. Notifications of requests that already
    /// completed or were aborted are dropped.
    pub fn deliver_fetch_progress(
        &mut self,
        progress: FetchProgress,
    ) -> Result<crate::TaskReport, crate::QueueError> {
        let Some(progress) = super::workers::progress(&self.js_mut().ctx, progress) else {
            return Ok(crate::TaskReport::idle());
        };
        if let Some(bridge) = self.js_mut().ctx.get_data::<Bridge>() {
            *bridge.progress_ready.borrow_mut() = Some(progress);
        }
        self.run_script_now("__lodeDeliverFetchProgress()")
    }
}
