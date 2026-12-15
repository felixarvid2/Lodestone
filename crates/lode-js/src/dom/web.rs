//! Document-independent globals, also installed in a standalone JS context.
mod blob;
pub(super) fn byte_source(v: &JsValue, ctx: &mut Context) -> JsResult<Vec<u8>> {
    encoding::bytes(v, ctx)
}
pub(super) fn blob_bytes(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    blob::read_blob(a, ctx)
}

pub(super) fn data_url(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let b = encoding::bytes(args.first().ok_or_else(illegal)?, ctx)?;
    Ok(JsString::from(BASE64_STANDARD.encode(b)).into())
}
mod crypto;
mod subtle;
struct Secure(bool);
pub(super) fn secure(ctx: &Context) -> bool {
    ctx.get_data::<Secure>().is_some_and(|s| s.0)
}
impl crate::JsContext {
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
mod pattern;
mod url;

use base64::{
    Engine as _, alphabet,
    engine::{GeneralPurpose, GeneralPurposeConfig},
    prelude::BASE64_STANDARD,
};
use boa_engine::{
    Context, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction, js_string,
};

use super::{errors, illegal, navigation::HistoryState, type_error};

const MAX_BYTES: usize = 1 << 20;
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
    Ok(JsString::from(decoded.into_iter().map(char::from).collect::<String>()).into())
}

fn structured_clone(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let value = args.first().ok_or_else(|| type_error("Missing value"))?;
    let proto = exception_proto(ctx)?;
    if let Some(options) = args.get(1).filter(|v| !v.is_null_or_undefined()) {
        let transfer = options
            .as_object()
            .ok_or_else(illegal)?
            .get(js_string!("transfer"), ctx)?;
        if !transfer.is_undefined()
            && !transfer.as_object().is_some_and(|o| {
                o.is_array()
                    && o.get(js_string!("length"), ctx)
                        .ok()
                        .and_then(|v| v.as_number())
                        == Some(0.0)
            })
        {
            return Err(errors::exception(
                &proto,
                "DataCloneError",
                "Transfer is not supported",
            ));
        }
    }
    HistoryState::copy(value, &proto, ctx)?.read(ctx)
}

pub(crate) fn install(ctx: &mut Context) -> JsResult<()> {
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
    super::platform::factory(ctx, include_str!("web/pattern.js"), &[pattern::groups])?;
    blob::install(ctx)?;
    super::platform::factory(ctx, include_str!("web/streams.js"), &[encoding::transfer])?;
    compression::install(ctx)?;
    Ok(())
}
