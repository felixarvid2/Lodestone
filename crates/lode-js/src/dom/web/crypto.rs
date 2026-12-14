//! Random bytes only. No fallback to a predictable generator on OS errors.
use super::{errors, exception_proto, illegal, type_error};
use boa_engine::{
    Context, JsResult, JsString, JsValue, NativeFunction,
    builtins::typed_array::TypedArrayKind,
    js_string,
    object::{
        ObjectInitializer,
        builtins::{JsArrayBuffer, JsTypedArray},
    },
    property::Attribute,
};

fn random(bytes: &mut [u8], ctx: &Context) -> JsResult<()> {
    let proto = exception_proto(ctx)?;
    getrandom::fill(bytes)
        .map_err(|_| errors::exception(&proto, "OperationError", "OS random source unavailable"))
}

fn values(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use TypedArrayKind::*;
    let input = args.first().ok_or_else(|| type_error("Missing array"))?;
    let proto = exception_proto(ctx)?;
    let mismatch = || {
        errors::exception(
            &proto,
            "TypeMismatchError",
            "Expected an integer typed array",
        )
    };
    let obj = input
        .as_object()
        .ok_or_else(|| type_error("Expected an ArrayBufferView"))?;
    let array = JsTypedArray::from_object(obj).map_err(|_| mismatch())?;
    if !matches!(
        array.kind(),
        Some(Int8 | Uint8 | Uint8Clamped | Int16 | Uint16 | Int32 | Uint32 | BigInt64 | BigUint64)
    ) {
        return Err(mismatch());
    }
    let len = array.byte_length(ctx)?;
    if len > 65536 {
        return Err(errors::exception(
            &proto,
            "QuotaExceededError",
            "More than 65536 bytes",
        ));
    }
    let start = array.byte_offset(ctx)?;
    let buf = JsArrayBuffer::from_object(array.buffer(ctx)?.as_object().ok_or_else(illegal)?)?;
    let mut buffer = buf.data_mut().ok_or_else(illegal)?;
    random(buffer.get_mut(start..start + len).ok_or_else(illegal)?, ctx)?;
    Ok(input.clone())
}

fn uuid(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let mut bytes = [0u8; 16];
    random(&mut bytes, ctx)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    use std::fmt::Write;
    let mut out = String::with_capacity(36);
    for (i, b) in bytes.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        let _ = write!(out, "{b:02x}");
    }
    Ok(JsString::from(out).into())
}

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let crypto = ObjectInitializer::new(ctx)
        .function(
            NativeFunction::from_fn_ptr(values),
            js_string!("getRandomValues"),
            1,
        )
        .function(
            NativeFunction::from_fn_ptr(uuid),
            js_string!("randomUUID"),
            0,
        )
        .build();
    ctx.register_global_property(
        js_string!("crypto"),
        crypto,
        Attribute::CONFIGURABLE | Attribute::ENUMERABLE,
    )
}
