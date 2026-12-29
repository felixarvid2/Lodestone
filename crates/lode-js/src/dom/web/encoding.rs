//! Encoding Standard §§ 7–8. BufferSource reads use Boa's internal
//! offsets, never properties which page code could replace.
use std::cell::RefCell;

use boa_engine::{
    Context, JsData, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction,
    js_string,
    object::{
        ConstructorBuilder, ObjectInitializer,
        builtins::{JsArrayBuffer, JsDataView, JsTypedArray, JsUint8Array},
    },
    property::Attribute,
};
use boa_gc::{Finalize, Trace};
use encoding_rs::{CoderResult, Decoder, DecoderResult, Encoding};

use super::{MAX_BYTES, attribute, input, limit};
use crate::dom::{illegal, method, type_error};

#[derive(JsData, Trace, Finalize)]
struct Encoder;

#[derive(JsData, Trace, Finalize)]
struct TextDecoder {
    #[unsafe_ignore_trace]
    encoding: &'static Encoding,
    fatal: bool,
    ignore_bom: bool,
    #[unsafe_ignore_trace]
    stream: RefCell<Option<Decoder>>,
}

pub(super) fn prototype(target: &JsValue, ctx: &mut Context) -> JsResult<JsObject> {
    target
        .as_object()
        .ok_or_else(illegal)?
        .get(js_string!("prototype"), ctx)?
        .as_object()
        .ok_or_else(illegal)
}

fn encoder(this: &JsValue) -> JsResult<()> {
    if this.as_object().is_some_and(|o| o.is::<Encoder>()) {
        Ok(())
    } else {
        Err(illegal())
    }
}

fn encode(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    encoder(this)?;
    let text = if args.first().is_none_or(JsValue::is_undefined) {
        String::new()
    } else {
        input(args, ctx)?.to_std_string_lossy()
    };
    Ok(JsUint8Array::from_iter(text.into_bytes(), ctx)?.into())
}

fn encode_into(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    encoder(this)?;
    let text = input(args, ctx)?;
    let output = JsUint8Array::from_object(
        args.get(1)
            .and_then(JsValue::as_object)
            .ok_or_else(illegal)?,
    )?;
    let buffer = JsArrayBuffer::from_object(output.buffer(ctx)?.as_object().ok_or_else(illegal)?)?;
    let start = output.byte_offset(ctx)?;
    let len = output.byte_length(ctx)?;
    let mut read = 0;
    let mut bytes = Vec::new();
    for c in char::decode_utf16(text.iter()) {
        let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
        if bytes.len() + c.len_utf8() > len {
            break;
        }
        bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        read += c.len_utf16();
    }
    buffer.write(start, &bytes, ctx)?;
    let written = bytes.len();
    Ok(ObjectInitializer::new(ctx)
        .property(js_string!("read"), read, Attribute::all())
        .property(js_string!("written"), written, Attribute::all())
        .build()
        .into())
}

/// Whether text of a document in `charset` goes out in another encoding than UTF-8.
pub fn encodes(charset: &str) -> bool {
    Encoding::for_label(charset.as_bytes())
        .is_some_and(|e| e.output_encoding() != encoding_rs::UTF_8)
}

/// The bytes of `text` in the encoding `charset`; a character that it does not have becomes a
/// decimal reference.
pub fn encode_text(text: &str, charset: &str) -> Vec<u8> {
    match Encoding::for_label(charset.as_bytes()) {
        Some(e) => e.encode(text).0.into_owned(),
        None => text.as_bytes().to_vec(),
    }
}

fn option(value: Option<&JsValue>, name: &str, ctx: &mut Context) -> JsResult<bool> {
    let Some(o) = value.filter(|v| !v.is_null_or_undefined()) else {
        return Ok(false);
    };
    Ok(o.as_object()
        .ok_or_else(illegal)?
        .get(JsString::from(name), ctx)?
        .to_boolean())
}

fn construct(target: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let proto = prototype(target, ctx)?;
    let encoding = if args.first().is_none_or(JsValue::is_undefined) {
        encoding_rs::UTF_8
    } else {
        let label = input(args, ctx)?.to_std_string_lossy();
        lode_html::Encoding::from_label(&label)
            .and_then(|e| Encoding::for_label_no_replacement(e.name().as_bytes()))
            .ok_or_else(|| JsNativeError::range().with_message("Unknown text encoding"))?
    };
    Ok(JsObject::from_proto_and_data(
        proto,
        TextDecoder {
            encoding,
            fatal: option(args.get(1), "fatal", ctx)?,
            ignore_bom: option(args.get(1), "ignoreBOM", ctx)?,
            stream: RefCell::default(),
        },
    )
    .into())
}

/// Internal byte stream ownership transfer. Never consult a page-supplied
/// buffer constructor, species, slice or transfer method.
pub(super) fn transfer(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let obj = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let buffer = JsArrayBuffer::from_object(obj)?;
    if buffer.byte_length(ctx) > MAX_BYTES {
        return Err(limit());
    }
    let bytes = buffer.to_vec(ctx).ok_or_else(illegal)?;
    buffer.detach(ctx)?;
    Ok(JsArrayBuffer::from_bytes(&bytes, ctx)?.into())
}

pub(super) fn bytes(value: &JsValue, ctx: &mut Context) -> JsResult<Vec<u8>> {
    if value.is_undefined() {
        return Ok(vec![]);
    }
    bytes_up_to(value, MAX_BYTES, ctx)?.ok_or_else(limit)
}

/// Whether `value` is a buffer or a view of one, and not of shared memory.
pub(super) fn is_buffer(value: &JsValue) -> bool {
    value.as_object().is_some_and(|o| {
        JsTypedArray::from_object(o.clone()).is_ok()
            || JsDataView::from_object(o.clone()).is_ok()
            || JsArrayBuffer::from_object(o).is_ok()
    })
}

/// File API, Encoding and Web Crypto copy the bytes available after argument conversion.
/// A detached source contributes zero bytes. Transfer callers still reject it.
pub(super) fn available_bytes(value: &JsValue, ctx: &mut Context) -> JsResult<Vec<u8>> {
    copy_bytes(value, MAX_BYTES, Detached::Empty, ctx)?.ok_or_else(limit)
}

/// The bytes of a buffer or a view of one, `None` when they are more than `max`.
pub(super) fn bytes_up_to(
    value: &JsValue,
    max: usize,
    ctx: &mut Context,
) -> JsResult<Option<Vec<u8>>> {
    copy_bytes(value, max, Detached::Reject, ctx)
}

enum Detached {
    Reject,
    Empty,
}

fn copy_bytes(
    value: &JsValue,
    max: usize,
    detached: Detached,
    ctx: &mut Context,
) -> JsResult<Option<Vec<u8>>> {
    let o = value.as_object().ok_or_else(illegal)?;
    // DataView properties can be shadowed on the instance. Use the original
    // accessors even when a page has also replaced the prototype getters.
    let view_field = |name: &'static str, ctx: &mut Context| {
        super::Lazy::of(ctx)?
            .record()
            .get(JsString::from(name), ctx)?
            .as_callable()
            .ok_or_else(illegal)?
            .call(&JsValue::undefined(), std::slice::from_ref(value), ctx)
    };
    let typed = JsTypedArray::from_object(o.clone()).ok();
    let view = typed.is_none() && JsDataView::from_object(o.clone()).is_ok();
    let backing = if let Some(array) = &typed {
        array.buffer(ctx)?.as_object().ok_or_else(illegal)?
    } else if view {
        view_field("dataViewBuffer", ctx)?
            .as_object()
            .ok_or_else(illegal)?
    } else {
        o
    };
    let buf = JsArrayBuffer::from_object(backing)?;
    if buf.is_detached(ctx) {
        return match detached {
            Detached::Empty => Ok(Some(Vec::new())),
            Detached::Reject => Err(illegal()),
        };
    }
    let (offset, len) = if let Some(array) = typed {
        (array.byte_offset(ctx)?, array.byte_length(ctx)?)
    } else if view {
        (
            view_field("dataViewOffset", ctx)?.to_length(ctx)? as usize,
            view_field("dataViewLength", ctx)?.to_length(ctx)? as usize,
        )
    } else {
        (0, buf.byte_length(ctx))
    };
    if len > max {
        return Ok(None);
    }
    buf.read(offset, len, ctx).map(Some).ok_or_else(illegal)
}

fn decoder<T>(this: &JsValue, f: impl FnOnce(&TextDecoder) -> JsResult<T>) -> JsResult<T> {
    let o = this.as_object().ok_or_else(illegal)?;
    let data = o.downcast_ref::<TextDecoder>().ok_or_else(illegal)?;
    f(&data)
}

fn decode(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    decoder(this, |_| Ok(()))?;
    let empty = JsValue::undefined();
    let input = args.first().unwrap_or(&empty);
    // Web IDL checks the BufferSource before the options dictionary. The
    // getter may mutate its bytes or reenter this decoder before the copy.
    if !input.is_undefined() && !is_buffer(input) {
        return Err(illegal());
    }
    let stream = option(args.get(1), "stream", ctx)?;
    // A BufferSource detached during dictionary conversion contributes
    // no bytes. Still run the decoder to flush any pending sequence.
    let bytes = if input.is_undefined() {
        Vec::new()
    } else {
        available_bytes(input, ctx)?
    };
    decoder(this, |d| {
        let mut engine = d.stream.take().unwrap_or_else(|| {
            if d.ignore_bom {
                d.encoding.new_decoder_without_bom_handling()
            } else {
                d.encoding.new_decoder_with_bom_removal()
            }
        });
        let mut text = String::with_capacity(
            engine
                .max_utf8_buffer_length(bytes.len())
                .ok_or_else(limit)?,
        );
        if d.fatal {
            if engine
                .decode_to_string_without_replacement(&bytes, &mut text, !stream)
                .0
                != DecoderResult::InputEmpty
            {
                return Err(type_error("Invalid encoded text"));
            }
        } else if engine.decode_to_string(&bytes, &mut text, !stream).0 != CoderResult::InputEmpty {
            return Err(limit());
        }
        if stream {
            d.stream.replace(Some(engine));
        }
        Ok(JsString::from(text).into())
    })
}

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let attr = Attribute::WRITABLE | Attribute::CONFIGURABLE;
    let mut e = ConstructorBuilder::new(
        ctx,
        NativeFunction::from_fn_ptr(|target, _, ctx| {
            Ok(JsObject::from_proto_and_data(prototype(target, ctx)?, Encoder).into())
        }),
    );
    e.name("TextEncoder").length(0);
    attribute(
        &mut e,
        "encoding",
        |this, _, _| {
            encoder(this)?;
            Ok(js_string!("utf-8").into())
        },
        None,
    );
    method(&mut e, "encode", 0, encode);
    method(&mut e, "encodeInto", 2, encode_into);
    let ctor = e.build().constructor();
    ctx.register_global_property(js_string!("TextEncoder"), ctor, attr)?;
    let mut d = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(construct));
    d.name("TextDecoder").length(0);
    attribute(
        &mut d,
        "encoding",
        |this, _, _| {
            decoder(this, |d| {
                Ok(JsString::from(d.encoding.name().to_ascii_lowercase()).into())
            })
        },
        None,
    );
    attribute(
        &mut d,
        "fatal",
        |this, _, _| decoder(this, |d| Ok(d.fatal.into())),
        None,
    );
    attribute(
        &mut d,
        "ignoreBOM",
        |this, _, _| decoder(this, |d| Ok(d.ignore_bom.into())),
        None,
    );
    method(&mut d, "decode", 0, decode);
    let ctor = d.build().constructor();
    ctx.register_global_property(js_string!("TextDecoder"), ctor, attr)
}
