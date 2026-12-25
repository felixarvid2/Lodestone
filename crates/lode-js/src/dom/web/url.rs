//! URL Standard §§ 6.1 and 6.2. The URL and its one live searchParams
//! object share a record. HTML hyperlinks supply their own document base.
//! Neither parsing nor serialization initiates navigation.
use std::cell::RefCell;

use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsValue, NativeFunction, Script, Source,
    js_string,
    object::{ConstructorBuilder, FunctionObjectBuilder, builtins::JsArray},
    property::Attribute,
};
use boa_gc::{Finalize, Trace};
use record::Record;
use url::{form_urlencoded, quirks};

use super::limit;
use crate::dom::{Native, illegal, method, navigation::MAX_URL_BYTES, observer, type_error};

mod record;
pub(in crate::dom) use record::hyperlink;

const MAX_PAIRS: usize = 2048;
type Pairs = Vec<(String, String)>;

#[derive(JsData, Trace, Finalize)]
struct UrlObject {
    params: JsObject,
}

#[derive(JsData, Trace, Finalize)]
struct Params {
    #[unsafe_ignore_trace]
    data: RefCell<Data>,
}

struct Data {
    url: Option<Record>,
    pairs: Pairs,
    // None after a URL write. Its query can still use raw URL syntax
    // (e.g. %20 and ~), so the first parameter edit must reserialize it.
    encoded_len: Option<usize>,
}

struct Classes {
    url: JsObject,
    params: JsObject,
    normalize: JsObject,
}

fn text(s: impl AsRef<str>) -> JsValue {
    JsString::from(s.as_ref()).into()
}

fn string(v: &JsValue, ctx: &mut Context) -> JsResult<String> {
    let s = v.to_string(ctx)?;
    if s.len() > MAX_URL_BYTES {
        return Err(limit());
    }
    let s = s.to_std_string_lossy();
    if s.len() > MAX_URL_BYTES {
        return Err(limit());
    }
    Ok(s)
}

fn argument(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<String> {
    string(
        args.get(i)
            .ok_or_else(|| type_error("Missing URL argument"))?,
        ctx,
    )
}

fn pairs(query: &str) -> JsResult<Pairs> {
    let v: Pairs = form_urlencoded::parse(query.as_bytes())
        .take(MAX_PAIRS + 1)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if v.len() > MAX_PAIRS {
        return Err(limit());
    }
    Ok(v)
}

fn serialize(pairs: &Pairs) -> JsResult<String> {
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    for (k, v) in pairs {
        serializer.append_pair(k, v);
    }
    let s = serializer.finish();
    if s.len() > MAX_URL_BYTES {
        return Err(limit());
    }
    Ok(s)
}

impl Data {
    fn with_url(url: Record) -> JsResult<Self> {
        if url.len() > MAX_URL_BYTES {
            return Err(limit());
        }
        let pairs = pairs(url.inner.query().unwrap_or_default())?;
        Ok(Self {
            url: Some(url),
            pairs,
            encoded_len: None,
        })
    }

    fn append(&mut self, key: String, value: String) -> JsResult<JsValue> {
        let Some(current) = self.encoded_len else {
            return self.change(|pairs| pairs.push((key, value)));
        };
        if self.pairs.len() >= MAX_PAIRS {
            return Err(limit());
        }
        // Both inputs are bounded by MAX_URL_BYTES. Count exactly what
        // the serializer writes, including '=' and an optional '&'. The
        // full URL always grows by one separator, either '?' or '&'.
        let encoded = |s: &str| {
            form_urlencoded::byte_serialize(s.as_bytes())
                .map(str::len)
                .sum::<usize>()
        };
        let pair = encoded(&key) + 1 + encoded(&value);
        let next = current + usize::from(current != 0) + pair;
        if next > MAX_URL_BYTES {
            return Err(limit());
        }
        if let Some(url) = &mut self.url {
            if url.len() + 1 + pair > MAX_URL_BYTES {
                return Err(limit());
            }
            url.inner.query_pairs_mut().append_pair(&key, &value);
        }
        self.pairs.push((key, value));
        self.encoded_len = Some(next);
        Ok(JsValue::undefined())
    }

    // Work on a private candidate so failed limit checks leave both views unchanged.
    fn change(&mut self, f: impl FnOnce(&mut Pairs)) -> JsResult<JsValue> {
        let mut next = self.pairs.clone();
        f(&mut next);
        if next.len() > MAX_PAIRS {
            return Err(limit());
        }
        let encoded = serialize(&next)?;
        if let Some(url) = &self.url {
            let mut url = url.clone();
            url.inner
                .set_query((!encoded.is_empty()).then_some(&encoded));
            if url.len() > MAX_URL_BYTES {
                return Err(limit());
            }
            self.url = Some(url);
        }
        self.encoded_len = Some(encoded.len());
        self.pairs = next;
        Ok(JsValue::undefined())
    }
}

fn params_object(proto: JsObject, data: Data) -> JsObject {
    JsObject::from_proto_and_data(
        proto,
        Params {
            data: RefCell::new(data),
        },
    )
}
fn with_params<T>(this: &JsValue, f: impl FnOnce(&mut Data) -> JsResult<T>) -> JsResult<T> {
    let obj = this.as_object().ok_or_else(illegal)?;
    let p = obj.downcast_ref::<Params>().ok_or_else(illegal)?;
    let mut data = p.data.try_borrow_mut().map_err(|_| illegal())?;
    f(&mut data)
}
fn params_of(this: &JsValue) -> JsResult<JsValue> {
    let o = this.as_object().ok_or_else(illegal)?;
    let u = o.downcast_ref::<UrlObject>().ok_or_else(illegal)?;
    Ok(u.params.clone().into())
}

fn parse(args: &[JsValue], ctx: &mut Context) -> JsResult<Option<Record>> {
    let value = argument(args, 0, ctx)?;
    let parsed = if let Some(b) = args.get(1).filter(|b| !b.is_undefined()) {
        record::absolute(&string(b, ctx)?).and_then(|base| record::relative(&base, &value))
    } else {
        record::absolute(&value)
    };
    Ok(parsed.ok())
}

/// Parse exactly as the URL constructor does, including the encoded size and
/// pair limits. URLPattern needs the original components without exposing a
/// temporary URL to accessors installed by page code.
pub(super) fn pattern_parts(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let parsed = parse(args, ctx)?.ok_or_else(|| type_error("Invalid URL"))?;
    let data = Data::with_url(parsed)?;
    let url = data.url.as_ref().ok_or_else(illegal)?;
    let path = url.pathname();
    let components = [
        url.inner.scheme(),
        quirks::username(&url.inner),
        quirks::password(&url.inner),
        url.hostname(),
        quirks::port(&url.inner),
        path.as_ref(),
        url.inner.query().unwrap_or_default(),
        url.inner.fragment().unwrap_or_default(),
    ];
    Ok(JsArray::from_iter(components.map(text), ctx).into())
}

fn make_url(url: Record, proto: JsObject, ctx: &Context) -> JsResult<JsValue> {
    let p = ctx
        .get_data::<Classes>()
        .ok_or_else(illegal)?
        .params
        .clone();
    let params = params_object(p, Data::with_url(url)?);
    Ok(JsObject::from_proto_and_data(proto, UrlObject { params }).into())
}

fn construct(target: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let proto = super::encoding::prototype(target, ctx)?;
    let url = parse(args, ctx)?.ok_or_else(|| type_error("Invalid URL"))?;
    make_url(url, proto, ctx)
}

fn get(this: &JsValue, part: &str) -> JsResult<JsValue> {
    with_params(&params_of(this)?, |data| {
        let url = data.url.as_ref().ok_or_else(illegal)?;
        let inner = &url.inner;
        Ok(match part {
            "origin" => text(url.origin()),
            "protocol" => text(quirks::protocol(inner)),
            "username" => text(quirks::username(inner)),
            "password" => text(quirks::password(inner)),
            "hostname" => text(url.hostname()),
            "host" => text(url.host()),
            "port" => text(quirks::port(inner)),
            "pathname" => text(url.pathname()),
            "search" => text(quirks::search(inner)),
            "hash" => text(quirks::hash(inner)),
            _ => text(url.href()),
        })
    })
}

fn set(this: &JsValue, part: &str, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let params = params_of(this)?;
    let value = argument(args, 0, ctx)?;
    with_params(&params, |data| {
        let mut url = data.url.clone().ok_or_else(illegal)?;
        let value = &value;
        match part {
            "href" => url = record::absolute(value).map_err(|_| type_error("Invalid URL"))?,
            "protocol" => {
                let _ = quirks::set_protocol(&mut url.inner, value);
            }
            "username" => {
                let _ = quirks::set_username(&mut url.inner, value);
            }
            "password" => {
                let _ = quirks::set_password(&mut url.inner, value);
            }
            "hostname" => record::host(&mut url, value, false),
            "host" => record::host(&mut url, value, true),
            "port" => {
                // A nonempty setter argument with no digits after removing
                // ASCII tabs and newlines must not clear the current port.
                if value.is_empty() || value.contains(|c| !matches!(c, '\t' | '\r' | '\n')) {
                    let _ = quirks::set_port(&mut url.inner, value);
                }
            }
            "pathname" => record::pathname(&mut url, value),
            "search" => quirks::set_search(&mut url.inner, value),
            "hash" => quirks::set_hash(&mut url.inner, value),
            _ => return Err(illegal()),
        }
        *data = Data::with_url(url)?;
        Ok(JsValue::undefined())
    })
}

fn construct_params(target: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let proto = super::encoding::prototype(target, ctx)?;
    let init = args.first().cloned().unwrap_or_default();
    let pairs = if init.is_undefined() {
        vec![]
    } else if init.is_object() {
        let normalize = ctx
            .get_data::<Classes>()
            .ok_or_else(illegal)?
            .normalize
            .clone();
        let list = normalize
            .call(
                &JsValue::undefined(),
                &[init, MAX_PAIRS.into(), MAX_URL_BYTES.into()],
                ctx,
            )?
            .as_object()
            .ok_or_else(illegal)?;
        let array = JsArray::from_object(list)?;
        let n = array.length(ctx)?;
        if n > 2 * MAX_PAIRS as u64 {
            return Err(limit());
        }
        // Record keys are USVStrings. Two distinct property names can
        // collapse to the same scalar string after surrogate replacement.
        // Overwrite in place, retaining duplicates only for sequences.
        let record = array.get(js_string!("record"), ctx)?.to_boolean();
        let mut positions = std::collections::HashMap::<String, usize>::new();
        let mut pairs = Pairs::new();
        for i in (0..n as u32).step_by(2) {
            let k = string(&array.get(i, ctx)?, ctx)?;
            let v = string(&array.get(i + 1, ctx)?, ctx)?;
            if record {
                if let Some(&j) = positions.get(&k) {
                    pairs[j].1 = v;
                    continue;
                }
                positions.insert(k.clone(), pairs.len());
            }
            pairs.push((k, v));
        }
        pairs
    } else {
        let s = string(&init, ctx)?;
        pairs(s.strip_prefix('?').unwrap_or(&s))?
    };
    let encoded_len = Some(serialize(&pairs)?.len());
    Ok(params_object(
        proto,
        Data {
            url: None,
            pairs,
            encoded_len,
        },
    )
    .into())
}

fn param_method(
    this: &JsValue,
    op: &str,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    // Check receiver and arity before calling a page conversion.
    // Drop the borrow first so conversions can update this same list.
    with_params(this, |_| Ok(()))?;
    let required = matches!(op, "append" | "set");
    if required && args.len() < 2 {
        return Err(type_error("Missing URL argument"));
    }
    let key = argument(args, 0, ctx)?;
    let value = if required
        || (matches!(op, "has" | "delete") && args.get(1).is_some_and(|v| !v.is_undefined()))
    {
        Some(argument(args, 1, ctx)?)
    } else {
        None
    };
    with_params(this, |p| {
        let matches =
            |(k, v): &(String, String)| *k == key && value.as_ref().is_none_or(|x| x == v);
        match op {
            "get" => Ok(p
                .pairs
                .iter()
                .find(|pair| matches(pair))
                .map_or(JsValue::null(), |(_, v)| text(v))),
            "getAll" => Ok(JsArray::from_iter(
                p.pairs
                    .iter()
                    .filter(|pair| matches(pair))
                    .map(|(_, v)| text(v)),
                ctx,
            )
            .into()),
            "has" => Ok(p.pairs.iter().any(matches).into()),
            "delete" => p.change(|pairs| pairs.retain(|pair| !matches(pair))),
            "append" => p.append(key, value.unwrap_or_default()),
            "set" => p.change(|pairs| {
                let mut v = value;
                pairs.retain_mut(|(name, old)| {
                    if *name != key {
                        return true;
                    }
                    let Some(new) = v.take() else { return false };
                    *old = new;
                    true
                });
                if let Some(new) = v {
                    pairs.push((key, new))
                }
            }),
            _ => Err(illegal()),
        }
    })
}

fn pair_at(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if args.len() == 1 {
        return with_params(&args[0], |_| Ok(JsValue::undefined()));
    }
    let index = args
        .get(1)
        .and_then(JsValue::as_number)
        .ok_or_else(illegal)? as usize;
    with_params(args.first().ok_or_else(illegal)?, |p| {
        Ok(p.pairs.get(index).map_or(JsValue::undefined(), |(k, v)| {
            JsArray::from_iter([text(k), text(v)], ctx).into()
        }))
    })
}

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

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let attr = Attribute::WRITABLE | Attribute::CONFIGURABLE;
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(construct_params));
    b.name("URLSearchParams").length(0);
    attribute(
        &mut b,
        "size",
        |t, _, _| with_params(t, |p| Ok(p.pairs.len().into())),
        None,
    );
    method(&mut b, "toString", 0, |t, _, _| {
        with_params(t, |p| Ok(text(serialize(&p.pairs)?)))
    });
    method(&mut b, "sort", 0, |t, _, _| {
        with_params(t, |p| {
            p.change(|pairs| pairs.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16())))
        })
    });
    macro_rules! params_methods {
        ($($name:literal : $len:literal),*) => {
            $(method(&mut b, $name, $len, |t, a, c| param_method(t, $name, a, c));)*
        }
    }
    params_methods!("get": 1, "getAll": 1, "append": 2, "set": 2, "has": 1, "delete": 1);
    let params = b.build();
    ctx.register_global_property(js_string!("URLSearchParams"), params.constructor(), attr)?;
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(construct));
    b.name("URL").length(1);
    macro_rules! parts {
        ($($name:literal),*) => {
            $(attribute(&mut b, $name, |t, _, _| get(t, $name), Some(|t, a, c| set(t, $name, a, c)));)*
        }
    }
    parts!(
        "href", "protocol", "username", "password", "host", "hostname", "port", "pathname",
        "search", "hash"
    );
    attribute(&mut b, "origin", |t, _, _| get(t, "origin"), None);
    attribute(&mut b, "searchParams", |t, _, _| params_of(t), None);
    method(&mut b, "toString", 0, |t, _, _| get(t, "href"));
    method(&mut b, "toJSON", 0, |t, _, _| get(t, "href"));
    b.static_method(
        NativeFunction::from_fn_ptr(|_, a, c| Ok(parse(a, c)?.is_some().into())),
        js_string!("canParse"),
        1,
    );
    b.static_method(
        NativeFunction::from_fn_ptr(|_, a, c| {
            let Some(url) = parse(a, c)? else {
                return Ok(JsValue::null());
            };
            make_url(
                url,
                c.get_data::<Classes>().ok_or_else(illegal)?.url.clone(),
                c,
            )
        }),
        js_string!("parse"),
        1,
    );
    let url = b.build();
    ctx.register_global_property(js_string!("URL"), url.constructor(), attr)?;
    let factory =
        Script::parse(Source::from_bytes(include_str!("url.js")), None, ctx)?.evaluate(ctx)?;
    let pair = NativeFunction::from_fn_ptr(pair_at).to_js_function(ctx.realm());
    let normalize = factory
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[pair.into()], ctx)?
        .as_callable()
        .ok_or_else(illegal)?;
    ctx.insert_data(Classes {
        params: params.prototype(),
        url: url.prototype(),
        normalize,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_appends_match_full_serialization_and_rejections() {
        let cases = [
            "https://example.org/?flag&x=%20&cat=~#fragment",
            "https://example.org/?#",
            "data:,abc",
            "file:///a/b?x=1%20#section",
            "custom:/path",
            "mailto:test@example.org?x=%ff",
        ];
        let strings = [
            "", " ", "~", "a+b %25", "='\"&?#/", "%", "å", "あ", "🙂", "\0\r\n\t",
        ];
        for source in cases {
            let url = record::absolute(source).unwrap();
            let mut fast = Data::with_url(url.clone()).unwrap();
            let mut slow = Data::with_url(url).unwrap();
            for i in 0..=strings.len() * strings.len() {
                let key = strings[i % strings.len()].to_owned();
                let value = if i % 23 == 14 {
                    "+".repeat(MAX_URL_BYTES / 2)
                } else {
                    strings[i / strings.len() % strings.len()].to_owned()
                };
                let actual = fast.append(key.clone(), value.clone());
                let expected = slow.change(|pairs| pairs.push((key, value)));
                assert_eq!(actual.is_ok(), expected.is_ok(), "{source} {i}");
                assert_eq!(fast.url, slow.url, "{source} {i}");
                assert_eq!(fast.pairs, slow.pairs);
                assert_eq!(fast.encoded_len, slow.encoded_len);
            }
        }
    }
}
