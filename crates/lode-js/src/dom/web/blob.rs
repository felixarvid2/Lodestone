//! Byte storage is private. Charge copies (including slices) to this realm
//! and release their charge when Boa collects the opaque handle.
use super::{MAX_BYTES, encoding, errors, exception_proto, illegal};
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsValue,
    object::builtins::{JsArrayBuffer, JsUint8Array},
};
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
/// Most bytes in all the blobs of a realm.
const MAX_TOTAL: usize = 64 << 20;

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

// The private slice and stream operations supply offsets into immutable data.
fn range<'a>(b: &'a [u8], offsets: &[JsValue]) -> JsResult<&'a [u8]> {
    let index = |i: usize, default: usize| {
        offsets
            .get(i)
            .and_then(JsValue::as_number)
            .map_or(default, |n| n as usize)
    };
    b.get(index(0, 0)..index(1, b.len())).ok_or_else(illegal)
}

fn append(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let value = args.get(1).ok_or_else(illegal)?;
    let part = if let Some(s) = value.as_string() {
        let native = args.get(2).and_then(JsValue::as_boolean) == Some(true);
        // Each CRLF pair may become one byte. Bound the input before
        // conversion and charge only the resulting bytes below.
        if s.len() > if native { 2 * MAX_BYTES } else { MAX_BYTES } {
            return Err(errors::exception(
                &exception_proto(ctx)?,
                "QuotaExceededError",
                "Blob byte limit",
            ));
        }
        let text = s.to_std_string_lossy();
        if native && text.contains('\r') {
            text.replace("\r\n", "\n").replace('\r', "\n").into_bytes()
        } else {
            text.into_bytes()
        }
    } else if let Some(obj) = value.as_object().filter(|o| o.is::<Data>()) {
        let d = obj.downcast_ref::<Data>().ok_or_else(illegal)?;
        range(&d.bytes.borrow(), &args[2..])?.to_vec()
    } else {
        encoding::available_bytes(value, ctx)?
    };
    let d = target.downcast_ref::<Data>().ok_or_else(illegal)?;
    let mut b = d.bytes.borrow_mut();
    let used = d.used.get() + part.len();
    if b.len() + part.len() > MAX_BYTES || used > MAX_TOTAL {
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
    let buffer = JsArrayBuffer::from_bytes(range(&b, &args[1..])?, ctx)?;
    Ok(JsUint8Array::from_array_buffer(buffer, ctx)?.into())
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
        &[
            allocate,
            append,
            read,
            discard,
            object_url,
            revoke_url,
            Context::unrecorded_regexp_exec,
        ],
    )?;
    ctx.insert_data(Reader(blob.as_callable().ok_or_else(illegal)?));
    crate::dom::navigation::install_copier(ctx, blob)
}

#[cfg(test)]
mod tests {
    use super::Reader;
    use crate::dom::fetch::FormFilesError;
    use crate::{JsContext, Limits, Value};
    use boa_engine::{Script, Source};
    use lode_dom::{Attribute, Document};
    use std::cell::RefCell;
    use std::rc::Rc;

    // The host reads the files of a multipart submission outside any script, through the Blob
    // reader, a JS function. Make it throw from a nested frame: the frame must not stay on
    // Boa's stack (see `base_frame.rs`), so the read has to run on the base frame.
    #[test]
    fn reading_form_files_releases_the_stack_after_an_uncaught_throw() {
        let mut d = Document::new();
        let root = d.root();
        let html = d.create_element("html", vec![]);
        d.append_child(root, html).unwrap();
        let form = d.create_element(
            "form",
            vec![
                Attribute::new("method", "post"),
                Attribute::new("enctype", "multipart/form-data"),
            ],
        );
        d.append_child(html, form).unwrap();
        let input = d.create_element(
            "input",
            vec![
                Attribute::new("type", "file"),
                Attribute::new("name", "f"),
                Attribute::new("id", "f"),
            ],
        );
        d.append_child(form, input).unwrap();
        let doc = Rc::new(RefCell::new(d));
        let mut c = JsContext::new(Limits {
            stack_size_limit: 4000,
            ..Limits::default()
        });
        c.attach_document(doc).unwrap();
        c.eval(
            "var t = new DataTransfer(); t.items.add(new File(['x'], 'a.txt'));\
             document.getElementById('f').files = t.files;",
        )
        .unwrap();
        let fake = Script::parse(
            Source::from_bytes(
                "(function (o, limit) { (function (a, b, c, d) { throw 1; })(o, limit, 1, 2); })",
            ),
            None,
            &mut c.ctx,
        )
        .unwrap()
        .evaluate(&mut c.ctx)
        .unwrap();
        c.ctx.insert_data(Reader(fake.as_object().unwrap().clone()));
        // Each read left the throwing frame on the stack: a few hundred exhausted it.
        for _ in 0..4000 {
            assert_eq!(c.form_files(form, None), Err(FormFilesError::TooLarge));
        }
        assert_eq!(
            c.eval("(function (a) { return a; })(7)"),
            Ok(Value::Number(7.0))
        );
    }
}
