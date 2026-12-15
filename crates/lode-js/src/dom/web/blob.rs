//! Byte storage is private. Charge copies (including slices) to this realm
//! and release their charge when Boa collects the opaque handle.
use super::{MAX_BYTES, encoding, errors, exception_proto, illegal};
use boa_engine::{Context, JsData, JsObject, JsResult, JsValue, object::builtins::JsUint8Array};
use boa_gc::{Finalize, Trace};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Trace, JsData)]
struct Data {
    #[unsafe_ignore_trace]
    bytes: RefCell<Vec<u8>>,
    #[unsafe_ignore_trace]
    used: Rc<Cell<usize>>,
}
impl Finalize for Data {
    fn finalize(&self) {
        self.used
            .set(self.used.get().saturating_sub(self.bytes.borrow().len()));
    }
}
struct Usage(Rc<Cell<usize>>);

fn allocate(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let used = ctx.get_data::<Usage>().ok_or_else(illegal)?.0.clone();
    Ok(JsObject::from_proto_and_data(
        None,
        Data {
            bytes: RefCell::default(),
            used,
        },
    )
    .into())
}

fn append(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let value = args.get(1).ok_or_else(illegal)?;
    let part = if let Some(s) = value.as_string() {
        if s.len() > MAX_BYTES {
            return Err(errors::exception(
                &exception_proto(ctx)?,
                "QuotaExceededError",
                "Blob byte limit",
            ));
        }
        s.to_std_string_lossy().into_bytes()
    } else if let Some(obj) = value.as_object().filter(|o| o.is::<Data>()) {
        let d = obj.downcast_ref::<Data>().ok_or_else(illegal)?;
        let b = d.bytes.borrow();
        let index = |i: usize, default: usize| {
            args.get(i)
                .and_then(JsValue::as_number)
                .map_or(default, |n| n as usize)
        };
        b.get(index(2, 0)..index(3, b.len()))
            .ok_or_else(illegal)?
            .to_vec()
    } else {
        encoding::bytes(value, ctx)?
    };
    let d = target.downcast_ref::<Data>().ok_or_else(illegal)?;
    let mut b = d.bytes.borrow_mut();
    let used = d.used.get() + part.len();
    if b.len() + part.len() > MAX_BYTES || used > 16 * MAX_BYTES {
        return Err(errors::exception(
            &exception_proto(ctx)?,
            "QuotaExceededError",
            "Blob byte limit",
        ));
    }
    b.extend_from_slice(&part);
    d.used.set(used);
    Ok(b.len().into())
}

fn discard(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let obj = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let d = obj.downcast_ref::<Data>().ok_or_else(illegal)?;
    let b = std::mem::take(&mut *d.bytes.borrow_mut());
    d.used.set(d.used.get().saturating_sub(b.len()));
    Ok(JsValue::undefined())
}

fn read(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let obj = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let d = obj.downcast_ref::<Data>().ok_or_else(illegal)?;
    let b = d.bytes.borrow();
    Ok(JsUint8Array::from_iter(b.iter().copied(), ctx)?.into())
}

/// `URL.createObjectURL`: copies the bytes into the document's `blob:` URL store (the fetch
/// host's core store); the type comes from the blob's private state.
fn object_url(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let obj = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let d = obj.downcast_ref::<Data>().ok_or_else(illegal)?;
    let bytes = d.bytes.borrow().clone();
    drop(d);
    let ty = args
        .get(1)
        .and_then(JsValue::as_string)
        .map(|s| s.to_std_string_lossy())
        .unwrap_or_default();
    let fail = |name: &str, message: &str| -> JsResult<JsValue> {
        Err(errors::exception(&exception_proto(ctx)?, name, message))
    };
    let Some(host) = crate::dom::fetch::host_of(ctx) else {
        return fail("SecurityError", "No blob URL store");
    };
    match host.create_object_url(bytes, &ty) {
        Ok(url) => Ok(boa_engine::JsString::from(url).into()),
        Err(crate::dom::fetch::ObjectUrlError::Quota) => {
            fail("QuotaExceededError", "Blob URL limit")
        }
        Err(crate::dom::fetch::ObjectUrlError::Security) => {
            fail("SecurityError", "Blob URLs are not available")
        }
    }
}

/// `URL.revokeObjectURL`: a no-op without a store or for an unknown URL.
fn revoke_url(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if let (Some(url), Some(host)) = (
        args.first().and_then(JsValue::as_string),
        crate::dom::fetch::host_of(ctx),
    ) && url.len() <= 4096
    {
        host.revoke_object_url(&url.to_std_string_lossy());
    }
    Ok(JsValue::undefined())
}

struct Reader(JsObject);
pub(super) fn read_blob(a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let f = ctx.get_data::<Reader>().ok_or_else(illegal)?.0.clone();
    f.call(&JsValue::undefined(), a, ctx)
}
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    ctx.insert_data(Usage(Rc::default()));
    let blob = crate::dom::platform::factory(
        ctx,
        include_str!("blob.js"),
        &[allocate, append, read, discard, object_url, revoke_url],
    )?;
    ctx.insert_data(Reader(blob.as_callable().ok_or_else(illegal)?));
    crate::dom::navigation::install_copier(ctx, blob)
}
