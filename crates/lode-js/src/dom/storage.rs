//! Window storage and the document cookie accessor. The host owns the
//! origin, partitions, persistence, quota and connection to the HTTP jar.
//! Keys and values are DOMStrings, including unpaired UTF-16 surrogates.

use std::{fmt, rc::Rc, sync::Arc};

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
pub const MAX_STORAGE_BYTES: usize = 10 * 1024 * 1024;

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

/// A change that another document made to storage it shares with this one: what a `storage`
/// event tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageNews {
    pub area: Area,
    /// `None` when everything was cleared.
    pub key: Option<Vec<u16>>,
    pub old: Option<Vec<u16>>,
    pub new: Option<Vec<u16>>,
    /// The address of the document that made it.
    pub url: String,
}

/// The values of a `StorageEvent`: `key`, `newValue`, `oldValue`, `storageArea` and `url`.
pub(super) fn event_members(
    news: Option<&StorageNews>,
    ctx: &mut Context,
) -> JsResult<Vec<JsValue>> {
    let Some(news) = news else {
        let url = js_string!("").into();
        return Ok(vec![
            JsValue::null(),
            JsValue::null(),
            JsValue::null(),
            JsValue::null(),
            url,
        ]);
    };
    let text = |t: &Option<Vec<u16>>| match t {
        Some(t) => JsString::from(t.as_slice()).into(),
        None => JsValue::null(),
    };
    let area = match news.area {
        Area::Local => js_string!("localStorage"),
        Area::Session => js_string!("sessionStorage"),
    };
    let area = ctx.global_object().get(area, ctx)?;
    Ok(vec![
        text(&news.key),
        text(&news.new),
        text(&news.old),
        area,
        JsString::from(news.url.as_str()).into(),
    ])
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

/// Only records already visible to document.cookie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieInfo {
    pub name: String,
    pub value: String,
    pub domain: Option<String>,
    pub path: String,
    pub secure: bool,
    pub expires: Option<i64>,
    pub same_site: &'static str,
}
pub(super) mod indexed;
pub use indexed::DatabaseArea;
pub(super) use indexed::install as install_indexed;
pub trait StorageHost {
    fn estimate(&self) -> Result<(usize, usize), StorageError> {
        Err(StorageError::Unavailable)
    }
    /// The databases of the origin, which its workers use too.
    fn databases(&self) -> Result<Arc<DatabaseArea>, StorageError> {
        Err(StorageError::Unavailable)
    }
    fn cookie_details(&self, _url: &Url) -> Vec<CookieInfo> {
        vec![]
    }
    fn allowed(&self) -> bool;
    fn len(&self, area: Area) -> Result<usize, StorageError>;
    fn key(&self, area: Area, index: usize) -> Result<Option<Vec<u16>>, StorageError>;
    fn get(&self, area: Area, key: &[u16]) -> Result<Option<Vec<u16>>, StorageError>;
    fn change(&self, area: Area, change: StorageChange<'_>) -> Result<(), StorageError>;
    /// Whether a cookie that is set here can be there afterwards.
    fn cookies_enabled(&self) -> bool {
        self.allowed()
    }
    fn cookie(&self, url: &Url) -> String;
    fn set_cookie(&self, url: &Url, value: &str);
}

#[derive(JsData, Trace, Finalize)]
struct Storage(#[unsafe_ignore_trace] Area);

/// The binding's `original` helper: gives the native `Storage` target behind its proxy.
struct StorageBrand(JsObject);

/// Whether `value` is a `Storage` (`localStorage` or `sessionStorage`), for a `Storage?`
/// WebIDL conversion. The proxies the binding returns hide the native target from the host.
pub(super) fn is_storage(value: &JsValue, ctx: &mut Context) -> JsResult<bool> {
    let Some(o) = value.as_object() else {
        return Ok(false);
    };
    if o.downcast_ref::<Storage>().is_some() {
        return Ok(true);
    }
    let Some(brand) = ctx.get_data::<StorageBrand>().map(|b| b.0.clone()) else {
        return Ok(false);
    };
    let target = brand.call(&JsValue::undefined(), std::slice::from_ref(value), ctx)?;
    Ok(target
        .as_object()
        .is_some_and(|o| o.downcast_ref::<Storage>().is_some()))
}

type Host = Rc<dyn StorageHost>;

pub(super) fn estimate(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = events::shared_of(ctx)?;
    let (usage, quota) = access(&s)?.estimate().map_err(|e| error(&s, e))?;
    Ok(
        boa_engine::object::builtins::JsArray::from_iter([JsValue::from(usage), quota.into()], ctx)
            .into(),
    )
}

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

impl crate::JsCtx<'_> {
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

/// `navigator.cookieEnabled`: whether `document.cookie` can be used here.
pub(super) fn cookies_work(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = super::events::shared_of(ctx)?;
    Ok(access(&s).is_ok_and(|h| h.cookies_enabled()).into())
}

fn install(ctx: &mut Context) -> JsResult<()> {
    ctx.insert_data(CookieWatch::default());
    super::platform::factory(
        ctx,
        include_str!("cookies.js"),
        &[snapshot, Context::unrecorded_regexp_exec],
    )?;
    let interface = interfaces::define(ctx, "Storage", None, members)?;
    for name in ["Storage", "CookieStore", "CookieChangeEvent"] {
        super::legacy::name_late(name, ctx)?;
    }
    let factory = boa_engine::Script::parse(
        boa_engine::Source::from_bytes(include_str!("storage.js")),
        None,
        ctx,
    )?
    .evaluate(ctx)?;
    let made = factory
        .as_callable()
        .ok_or_else(illegal)?
        .call(
            &JsValue::undefined(),
            &[interface.proto.clone().into()],
            ctx,
        )?
        .as_object()
        .ok_or_else(illegal)?;
    let wrap = made.get(0u32, ctx)?.as_callable().ok_or_else(illegal)?;
    let original = made.get(1u32, ctx)?.as_object().ok_or_else(illegal)?;
    ctx.insert_data(StorageBrand(original));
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

#[derive(Default)]
struct CookieWatch(std::cell::RefCell<Option<(Url, Vec<CookieInfo>)>>);

fn visible(s: &Shared) -> JsResult<(Url, Vec<CookieInfo>)> {
    let mut url = super::navigation::document_url(s)
        .ok_or_else(|| s.exc("SecurityError", "No active document"))?;
    url.set_fragment(None);
    let list = access(s)?.cookie_details(&url);
    Ok((url, list))
}
fn snapshot(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use boa_engine::object::builtins::JsArray;
    let s = events::shared_of(ctx)?;
    let (url, items) = visible(&s)?;
    if let Some(target) = a.first().and_then(JsValue::as_string)
        && (target.len() > 4096
            || url
                .join(&target.to_std_string_escaped())
                .ok()
                .is_none_or(|mut u| {
                    u.set_fragment(None);
                    u != url
                }))
    {
        return Err(type_error("Cookie URL must match document"));
    }
    if a.get(1).is_some_and(JsValue::to_boolean) {
        *ctx.get_data::<CookieWatch>()
            .ok_or_else(illegal)?
            .0
            .borrow_mut() = Some((url, items.clone()));
    }
    let rows = items
        .into_iter()
        .map(|c| {
            JsValue::from(JsArray::from_iter(
                [
                    JsString::from(c.name).into(),
                    JsString::from(c.value).into(),
                    super::string_or_null(c.domain),
                    JsString::from(c.path).into(),
                    c.secure.into(),
                    c.expires
                        .map_or_else(JsValue::null, |v| JsValue::from(v as f64 * 1000.)),
                    JsString::from(c.same_site).into(),
                ],
                ctx,
            ))
        })
        .collect::<Vec<_>>();
    Ok(JsArray::from_iter(rows, ctx).into())
}
impl crate::JsCtx<'_> {
    pub fn flush_cookie_changes(&mut self) -> Option<Result<crate::Value, crate::JsError>> {
        let watch = self.ctx.get_data::<CookieWatch>()?;
        let same = {
            let last = watch.0.borrow();
            let last = last.as_ref()?;
            &visible(self.dom.as_ref()?).ok()? == last
        };
        if same {
            None
        } else {
            Some(self.eval("__lodeCookieChange()"))
        }
    }
}
