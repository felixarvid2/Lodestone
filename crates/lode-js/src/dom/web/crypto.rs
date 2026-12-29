//! Random bytes only. No fallback to a predictable generator on OS errors.
use super::{errors, exception_proto, illegal, type_error};
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsValue, NativeFunction,
    builtins::typed_array::TypedArrayKind,
    js_string,
    object::{
        FunctionObjectBuilder, ObjectInitializer,
        builtins::{JsArrayBuffer, JsTypedArray},
    },
    property::{Attribute, PropertyDescriptor},
};
use boa_gc::{Finalize, Trace};

fn random(bytes: &mut [u8], ctx: &Context) -> JsResult<()> {
    let proto = exception_proto(ctx)?;
    getrandom::fill(bytes)
        .map_err(|_| errors::exception(&proto, "OperationError", "OS random source unavailable"))
}

/// The data of `crypto`, by which its methods know it.
#[derive(JsData, Trace, Finalize)]
struct Crypto;

fn brand(this: &JsValue) -> JsResult<()> {
    match this.as_object() {
        Some(o) if o.is::<Crypto>() => Ok(()),
        _ => Err(type_error("Illegal invocation")),
    }
}

fn values(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use TypedArrayKind::*;
    brand(this)?;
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
    let mut bytes = vec![0; len];
    random(&mut bytes, ctx)?;
    buf.write(start, &bytes, ctx)?;
    Ok(input.clone())
}

fn uuid(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    brand(this)?;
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

/// `crypto` and its interface `Crypto`, which pages use to detect the API.
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let prototype = ObjectInitializer::new(ctx)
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
    let illegal_constructor =
        NativeFunction::from_fn_ptr(|_, _, _| Err(type_error("Illegal constructor")));
    let interface = FunctionObjectBuilder::new(ctx.realm(), illegal_constructor)
        .name(js_string!("Crypto"))
        .length(0)
        .constructor(true)
        .build();
    interface.define_property_or_throw(
        js_string!("prototype"),
        PropertyDescriptor::builder()
            .value(prototype.clone())
            .writable(false)
            .enumerable(false)
            .configurable(false),
        ctx,
    )?;
    let hidden = Attribute::WRITABLE | Attribute::CONFIGURABLE;
    prototype.define_property_or_throw(
        js_string!("constructor"),
        PropertyDescriptor::builder()
            .value(interface.clone())
            .writable(true)
            .enumerable(false)
            .configurable(true),
        ctx,
    )?;
    ctx.register_global_property(js_string!("Crypto"), interface, hidden)?;
    let crypto = JsObject::from_proto_and_data(prototype, Crypto);
    ctx.register_global_property(
        js_string!("crypto"),
        crypto,
        Attribute::CONFIGURABLE | Attribute::ENUMERABLE,
    )
}
