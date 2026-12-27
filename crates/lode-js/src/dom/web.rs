//! Document-independent globals, also installed in a standalone JS context.
mod blob;
pub(super) fn byte_source(v: &JsValue, ctx: &mut Context) -> JsResult<Vec<u8>> {
    encoding::bytes(v, ctx)
}
/// The bytes of a buffer or a view of one, `None` when they are more than `max`.
pub(super) fn bytes_up_to(v: &JsValue, max: usize, ctx: &mut Context) -> JsResult<Option<Vec<u8>>> {
    encoding::bytes_up_to(v, max, ctx)
}
pub(super) fn blob_bytes(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    blob::read_blob(a, ctx)
}

fn binary_string(bytes: Vec<u8>) -> JsValue {
    JsString::from(bytes.into_iter().map(char::from).collect::<String>()).into()
}

pub(super) fn binary(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    Ok(binary_string(encoding::bytes(
        args.first().ok_or_else(illegal)?,
        ctx,
    )?))
}

pub(super) fn data_url(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let b = encoding::bytes(args.first().ok_or_else(illegal)?, ctx)?;
    Ok(JsString::from(BASE64_STANDARD.encode(b)).into())
}
mod crypto;
pub(super) mod intl;
pub(super) mod subtle;
mod time_zones;
pub(super) mod wasm;
pub(super) use subtle::SUBTLE;
struct Secure(bool);
pub(super) fn secure(ctx: &Context) -> bool {
    ctx.get_data::<Secure>().is_some_and(|s| s.0)
}
impl crate::JsCtx<'_> {
    /// Set from trusted window ancestry before the document is installed.
    pub fn set_secure_context(&mut self, secure: bool) {
        self.ctx.insert_data(Secure(secure));
    }
}
pub(super) fn install_context(ctx: &mut Context) -> JsResult<()> {
    let secure = secure(ctx);
    ctx.register_global_property(
        js_string!("isSecureContext"),
        secure,
        boa_engine::property::Attribute::empty(),
    )?;
    if secure {
        subtle::install(ctx)?
    }
    Ok(())
}
mod compression;
mod encoding;
pub use encoding::{encode_text, encodes};
mod pattern;
mod url;
pub(super) use url::hyperlink;

use base64::{
    Engine as _, alphabet,
    engine::{GeneralPurpose, GeneralPurposeConfig},
    prelude::BASE64_STANDARD,
};
use boa_engine::{
    Context, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction, js_string,
    object::{ConstructorBuilder, FunctionObjectBuilder},
    property::Attribute,
};

use super::{
    Native, errors, illegal,
    lazy::{self, Lazy},
    navigation::state::{HistoryState, MAX_DATA_BYTES},
    observer,
    transferables::Transferables,
    type_error,
};

/// Web IDL gives accessor functions their own names and arities.
fn attribute(b: &mut ConstructorBuilder<'_>, name: &str, read: Native, write: Option<Native>) {
    let get = FunctionObjectBuilder::new(b.context().realm(), NativeFunction::from_fn_ptr(read))
        .name(JsString::from(format!("get {name}")))
        .length(0)
        .build();
    let set = write.map(|f| {
        FunctionObjectBuilder::new(b.context().realm(), observer::native(f))
            .name(JsString::from(format!("set {name}")))
            .length(1)
            .build()
    });
    b.accessor(
        JsString::from(name),
        Some(get),
        set,
        Attribute::CONFIGURABLE | Attribute::ENUMERABLE,
    );
}

/// Most text or data that one call converts, and most that one `Blob` holds: as much as a
/// document or a picture has.
const MAX_BYTES: usize = 16 << 20;
struct ExceptionPrototype(JsObject);

pub(super) fn exception_proto(ctx: &Context) -> JsResult<JsObject> {
    ctx.get_data::<ExceptionPrototype>()
        .map(|v| v.0.clone())
        .ok_or_else(illegal)
}

fn limit() -> boa_engine::JsError {
    JsNativeError::range()
        .with_message("Web API input exceeds the size limit")
        .into()
}

fn input(args: &[JsValue], ctx: &mut Context) -> JsResult<JsString> {
    let s = args
        .first()
        .ok_or_else(|| type_error("Missing input"))?
        .to_string(ctx)?;
    if s.len() > MAX_BYTES {
        return Err(limit());
    }
    Ok(s)
}

fn btoa(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = input(args, ctx)?;
    let proto = exception_proto(ctx)?;
    let bytes = s
        .iter()
        .map(|u| {
            u8::try_from(u).map_err(|_| {
                errors::exception(&proto, "InvalidCharacterError", "Expected a byte string")
            })
        })
        .collect::<JsResult<Vec<_>>>()?;
    Ok(JsString::from(BASE64_STANDARD.encode(bytes)).into())
}

// Infra's forgiving-base64 decode ignores unused trailing bits and permits
// omitted padding. A single '=' on a two-character input is not valid.
fn atob(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let proto = exception_proto(ctx)?;
    let invalid = || errors::exception(&proto, "InvalidCharacterError", "Invalid base64");
    let mut bytes = input(args, ctx)?
        .iter()
        .filter(|n| !matches!(n, 9 | 10 | 12 | 13 | 32))
        .map(|n| u8::try_from(n).map_err(|_| invalid()))
        .collect::<JsResult<Vec<_>>>()?;
    if bytes.len().is_multiple_of(4) {
        for _ in 0..2 {
            if bytes.last() != Some(&b'=') {
                break;
            }
            bytes.pop();
        }
    }
    if bytes.contains(&b'=') || bytes.len() % 4 == 1 {
        return Err(invalid());
    }
    while !bytes.len().is_multiple_of(4) {
        bytes.push(b'=');
    }
    let engine = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
    );
    let decoded = engine.decode(bytes).map_err(|_| invalid())?;
    Ok(binary_string(decoded))
}

fn structured_clone(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let value = args.first().ok_or_else(|| type_error("Missing value"))?;
    let proto = exception_proto(ctx)?;
    let list = match args.get(1).filter(|v| !v.is_null_or_undefined()) {
        Some(options) => options
            .as_object()
            .ok_or_else(illegal)?
            .get(js_string!("transfer"), ctx)?,
        None => JsValue::undefined(),
    };
    let transfer = Transferables::read_buffers(&list, &proto, ctx)?;
    let copy = HistoryState::message_copy(value, &proto, ctx, &transfer, MAX_DATA_BYTES)?;
    transfer.check(&proto, ctx)?;
    transfer.detach(ctx)?;
    copy.read(ctx)
}

pub(crate) fn install(ctx: &mut Context) -> JsResult<()> {
    super::event_handlers::install_to_string(ctx)?;
    let proto = errors::install(ctx)?;
    ctx.insert_data(ExceptionPrototype(proto));
    for (name, f) in [
        ("atob", atob as super::Native),
        ("btoa", btoa),
        ("structuredClone", structured_clone),
    ] {
        ctx.register_global_builtin_callable(
            JsString::from(name),
            1,
            NativeFunction::from_fn_ptr(f),
        )?;
    }
    crypto::install(ctx)?;
    encoding::install(ctx)?;
    url::install(ctx)?;
    // Before any page script: the context is being made.
    Lazy::install(ctx)?;
    let lazy = Lazy::of(ctx)?;
    let global = ctx.global_object();
    let ctors = ctx.intrinsics().constructors();
    let (n, b, d, s) = (
        ctors.number().prototype(),
        ctors.bigint().prototype(),
        ctors.date().prototype(),
        ctors.string().prototype(),
    );
    lazy.defer(
        ctx,
        &intl::BINDING,
        &[
            (&global, "Intl", lazy::HIDDEN),
            (&n, "toLocaleString", lazy::METHOD | lazy::LANGUAGE),
            (&b, "toLocaleString", lazy::METHOD | lazy::LANGUAGE),
            (&s, "localeCompare", lazy::METHOD | lazy::LANGUAGE),
            (&d, "toLocaleString", lazy::METHOD | lazy::LANGUAGE),
            (&d, "toLocaleDateString", lazy::METHOD | lazy::LANGUAGE),
            (&d, "toLocaleTimeString", lazy::METHOD | lazy::LANGUAGE),
        ],
    )?;
    let ensure = lazy.defer(
        ctx,
        &wasm::BINDING,
        &[(&global, "WebAssembly", lazy::HIDDEN)],
    )?;
    super::navigation::lend(ctx, lazy.record(), "wasm", ensure)?;
    lazy.defer(ctx, &PATTERN, &[(&global, "URLPattern", lazy::HIDDEN)])?;
    blob::install(ctx)?;
    compression::install(ctx);
    // What streams.js reads at install beyond the record, read where it used to be installed.
    let captured = lazy::capture(ctx, STREAMS_CAPTURE)?;
    let blob = captured
        .as_object()
        .ok_or_else(illegal)?
        .get(js_string!("BlobPrototype"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let mut surface = vec![
        (&blob, "stream", lazy::METHOD),
        (&blob, "textStream", lazy::METHOD),
    ];
    surface.extend(STREAM_GLOBALS.iter().map(|&k| (&global, k, lazy::HIDDEN)));
    let ensure = lazy.defer_with(ctx, &STREAMS, &surface, Some(captured))?;
    ctx.insert_data(Streams(ensure));
    Ok(())
}

/// URLPattern, installed lazily (see `lazy.rs`): nothing reads it at install and Rust never calls
/// into it.
pub(super) static PATTERN: lazy::Binding = lazy::Binding {
    source: include_str!("web/pattern.js"),
    hooks: &[pattern::groups, url::pattern_parts, pattern::canonical],
};

/// The streams and compression streams, installed lazily (see `lazy.rs`): Rust never calls into
/// them, and the one binding that uses them, fetch, gets them through [`Streams`] when a body
/// needs a stream.
pub(super) static STREAMS: lazy::Binding = lazy::Binding {
    source: include_str!(concat!(env!("OUT_DIR"), "/streams.js")),
    hooks: &[
        compression::open,
        compression::step,
        encoding::transfer,
        super::fetch::watch_signal,
        blob_bytes,
    ],
};

/// The globals of [`STREAMS`], in the order it defines them.
const STREAM_GLOBALS: &[&str] = &[
    "ReadableStream",
    "ReadableStreamDefaultReader",
    "ReadableStreamDefaultController",
    "ReadableStreamBYOBReader",
    "ReadableStreamBYOBRequest",
    "ReadableByteStreamController",
    "WritableStream",
    "WritableStreamDefaultWriter",
    "WritableStreamDefaultController",
    "TransformStream",
    "TransformStreamDefaultController",
    "TextEncoderStream",
    "TextDecoderStream",
    "CountQueuingStrategy",
    "ByteLengthQueuingStrategy",
    "CompressionStream",
    "DecompressionStream",
];

/// The built-ins [`STREAMS`] reads while it installs, captured when the context is made.
const STREAMS_CAPTURE: &str = include_str!("web/streams_capture.js");

/// The streams binding's `ensure` function, for fetch.
pub(super) struct Streams(pub JsObject);

// Return UTF-16 boundaries rather than exposing the Rust byte offsets.
fn segments(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use unicode_segmentation::UnicodeSegmentation;
    let input = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if input.len() > 65536 {
        return Err(limit());
    }
    let s = input.to_std_string_lossy();
    let mode = args.get(1).and_then(JsValue::as_number).unwrap_or_default();
    let parts: Box<dyn Iterator<Item = &str> + '_> = match mode as u8 {
        1 => Box::new(s.split_word_bounds()),
        2 => Box::new(s.split_sentence_bounds()),
        _ => Box::new(s.graphemes(true)),
    };
    let mut end = 0;
    let mut result = Vec::new();
    for p in parts {
        if result.len() >= 32768 {
            return Err(limit());
        }
        end += p.encode_utf16().count();
        result.push(JsValue::from(end));
        result.push(JsValue::from(p.chars().any(char::is_alphanumeric)));
    }
    Ok(boa_engine::object::builtins::JsArray::from_iter(result, ctx).into())
}
