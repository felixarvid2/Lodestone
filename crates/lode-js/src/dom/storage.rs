//! Window storage and the document cookie accessor. The host owns the
//! origin, partitions, persistence, quota and connection to the HTTP jar.
//! Keys and values are DOMStrings, including unpaired UTF-16 surrogates.

use std::{fmt, rc::Rc};

use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsValue, NativeFunction, js_string,
    property::PropertyDescriptor,
};
use boa_gc::{Finalize, Trace};
use url::Url;

use super::{
    Builder, Shared, accessor, events, getter, illegal, interfaces, method, this_document,
    type_error,
};

/// An upper bound before copying a JS string out of the VM.
pub const MAX_STORAGE_BYTES: usize = 5 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Local,
    Session,
}

/// One validated update, passed to a storage backend before committing it in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageChange<'a> {
    Set { key: &'a [u16], value: &'a [u16] },
    Remove { key: &'a [u16] },
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageError {
    QuotaExceeded,
    Unavailable,
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::QuotaExceeded => "web storage quota exceeded",
            Self::Unavailable => "web storage unavailable",
        })
    }
}
impl std::error::Error for StorageError {}

pub trait StorageHost {
    fn allowed(&self) -> bool;
    fn len(&self, area: Area) -> Result<usize, StorageError>;
    fn key(&self, area: Area, index: usize) -> Result<Option<Vec<u16>>, StorageError>;
    fn get(&self, area: Area, key: &[u16]) -> Result<Option<Vec<u16>>, StorageError>;
    fn change(&self, area: Area, change: StorageChange<'_>) -> Result<(), StorageError>;
    fn cookie(&self, url: &Url) -> String;
    fn set_cookie(&self, url: &Url, value: &str);
}

#[derive(JsData, Trace, Finalize)]
struct Storage(#[unsafe_ignore_trace] Area);

type Host = Rc<dyn StorageHost>;

fn access(s: &Shared) -> JsResult<Host> {
    s.storage
        .borrow()
        .as_ref()
        .filter(|h| h.allowed())
        .cloned()
        .ok_or_else(|| s.exc("SecurityError", "storage requires a web origin"))
}

fn error(s: &Shared, e: StorageError) -> boa_engine::JsError {
    let name = match e {
        StorageError::QuotaExceeded => "QuotaExceededError",
        StorageError::Unavailable => "SecurityError",
    };
    s.exc(name, e.to_string())
}

fn receiver(this: &JsValue, ctx: &Context) -> JsResult<(Rc<Shared>, Host, Area)> {
    let obj = this.as_object().ok_or_else(illegal)?;
    let area = obj.downcast_ref::<Storage>().ok_or_else(illegal)?.0;
    let s = events::shared_of(ctx)?;
    let host = access(&s)?;
    Ok((s, host, area))
}

fn units(s: &Shared, value: &JsValue, ctx: &mut Context) -> JsResult<Vec<u16>> {
    let string = value.to_string(ctx)?;
    if string.len() > MAX_STORAGE_BYTES / 2 {
        return Err(error(s, StorageError::QuotaExceeded));
    }
    Ok(string.iter().collect())
}

fn optional(value: Option<Vec<u16>>) -> JsValue {
    value.map_or_else(JsValue::null, |v| JsString::from(v.as_slice()).into())
}

fn members(b: &mut Builder<'_>) {
    getter(b, "length", |this, _, ctx| {
        let (s, host, area) = receiver(this, ctx)?;
        Ok((host.len(area).map_err(|e| error(&s, e))? as f64).into())
    });
    method(b, "key", 1, |this, args, ctx| {
        let (s, host, area) = receiver(this, ctx)?;
        let index = args
            .first()
            .ok_or_else(|| type_error("key requires an index"))?
            .to_u32(ctx)?;
        Ok(optional(
            host.key(area, index as usize).map_err(|e| error(&s, e))?,
        ))
    });
    method(b, "getItem", 1, |this, args, ctx| {
        let (s, host, area) = receiver(this, ctx)?;
        let key = units(
            &s,
            args.first()
                .ok_or_else(|| type_error("getItem requires a key"))?,
            ctx,
        )?;
        Ok(optional(host.get(area, &key).map_err(|e| error(&s, e))?))
    });
    method(b, "setItem", 2, |this, args, ctx| {
        let (s, host, area) = receiver(this, ctx)?;
        let [key, value, ..] = args else {
            return Err(type_error("setItem requires a key and value"));
        };
        let key = units(&s, key, ctx)?;
        let value = units(&s, value, ctx)?;
        host.change(
            area,
            StorageChange::Set {
                key: &key,
                value: &value,
            },
        )
        .map_err(|e| error(&s, e))?;
        Ok(JsValue::undefined())
    });
    method(b, "removeItem", 1, |this, args, ctx| {
        let (s, host, area) = receiver(this, ctx)?;
        let key = units(
            &s,
            args.first()
                .ok_or_else(|| type_error("removeItem requires a key"))?,
            ctx,
        )?;
        host.change(area, StorageChange::Remove { key: &key })
            .map_err(|e| error(&s, e))?;
        Ok(JsValue::undefined())
    });
    method(b, "clear", 0, |this, _, ctx| {
        let (s, host, area) = receiver(this, ctx)?;
        host.change(area, StorageChange::Clear)
            .map_err(|e| error(&s, e))?;
        Ok(JsValue::undefined())
    });
}

pub(super) fn document_members(b: &mut Builder<'_>) {
    accessor(
        b,
        "cookie",
        |this, _, _| {
            let (_, s) = this_document(this)?;
            let Some(url) = super::navigation::document_url(&s) else {
                return Ok(js_string!("").into());
            };
            Ok(JsString::from(access(&s)?.cookie(&url)).into())
        },
        |this, args, ctx| {
            let (_, s) = this_document(this)?;
            let value = args.first().cloned().unwrap_or_default().to_string(ctx)?;
            let Some(url) = super::navigation::document_url(&s) else {
                return Ok(JsValue::undefined());
            };
            let host = access(&s)?;
            // The network jar performs the final check on encoded bytes.
            if value.len() <= 4096 {
                host.set_cookie(&url, &value.to_std_string_lossy());
            }
            Ok(JsValue::undefined())
        },
    );
}

impl crate::JsContext {
    /// Install storage only on an active document, with the embedding page's origin.
    pub fn attach_storage(&mut self, host: Host) -> Result<(), crate::JsError> {
        let shared = self
            .dom
            .as_ref()
            .ok_or_else(|| crate::JsError::Thrown("no document".into()))?;
        if shared.storage.borrow().is_some() {
            return Err(crate::JsError::Thrown("storage already attached".into()));
        }
        install(&mut self.ctx).map_err(crate::convert_error)?;
        *shared.storage.borrow_mut() = Some(host);
        Ok(())
    }
}

fn install(ctx: &mut Context) -> JsResult<()> {
    let interface = interfaces::define(ctx, "Storage", None, members)?;
    let factory = boa_engine::Script::parse(
        boa_engine::Source::from_bytes(include_str!("storage.js")),
        None,
        ctx,
    )?
    .evaluate(ctx)?;
    let wrap = factory
        .as_callable()
        .ok_or_else(illegal)?
        .call(
            &JsValue::undefined(),
            &[interface.proto.clone().into()],
            ctx,
        )?
        .as_callable()
        .ok_or_else(illegal)?;
    for (name, area) in [
        ("localStorage", Area::Local),
        ("sessionStorage", Area::Session),
    ] {
        let object = JsObject::from_proto_and_data(interface.proto.clone(), Storage(area));
        let object = wrap
            .call(&JsValue::undefined(), &[object.into()], ctx)?
            .as_object()
            .ok_or_else(illegal)?;
        let get = NativeFunction::from_copy_closure_with_captures(
            |_, _, obj: &JsObject, ctx| {
                let s = events::shared_of(ctx)?;
                access(&s)?;
                Ok(obj.clone().into())
            },
            object,
        )
        .to_js_function(ctx.realm());
        ctx.global_object().define_property_or_throw(
            JsString::from(name),
            PropertyDescriptor::builder()
                .get(get)
                .enumerable(true)
                .configurable(true),
            ctx,
        )?;
    }
    Ok(())
}
