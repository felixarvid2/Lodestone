//! Secret bytes live only in opaque, realm-local handles. The bootstrap binds
//! algorithm and usage to each handle before exposing a CryptoKey.
use super::{encoding, errors, exception_proto, illegal};
use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD};
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsValue, NativeFunction,
    object::{FunctionObjectBuilder, builtins::JsUint8Array},
};
use boa_gc::{Finalize, Trace};
use ring::{aead, digest, hkdf, hmac, pbkdf2};
use std::{cell::Cell, num::NonZeroU32, rc::Rc};
struct Usage(Rc<Cell<usize>>);

/// How many bytes HKDF is asked for.
struct Length(usize);
impl hkdf::KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

#[derive(JsData, Trace)]
struct Secret {
    #[unsafe_ignore_trace]
    data: Vec<u8>,
    extractable: bool,
    #[unsafe_ignore_trace]
    used: Rc<Cell<usize>>,
}
impl Finalize for Secret {
    fn finalize(&self) {
        self.used.set(self.used.get().saturating_sub(1))
    }
}
fn secret(ctx: &Context, data: Vec<u8>, export: bool) -> JsResult<JsValue> {
    let used = ctx.get_data::<Usage>().ok_or_else(illegal)?.0.clone();
    if used.get() >= 256 {
        return Err(errors::exception(
            &exception_proto(ctx)?,
            "QuotaExceededError",
            "Too many keys",
        ));
    }
    used.set(used.get() + 1);
    Ok(JsObject::from_proto_and_data(
        None,
        Secret {
            data,
            extractable: export,
            used,
        },
    )
    .into())
}
fn buffer(data: Vec<u8>, ctx: &mut Context) -> JsResult<JsValue> {
    JsUint8Array::from_iter(data, ctx)?.buffer(ctx)
}
fn run(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let err_proto = exception_proto(ctx)?;
    let error = |n, m| errors::exception(&err_proto, n, m);
    let bad = || {
        error(
            "OperationError",
            "Invalid parameters, authentication failure or operation limit",
        )
    };
    let str_at = |i: usize| {
        a.get(i)
            .and_then(JsValue::as_string)
            .map(|s| s.to_std_string_escaped())
            .unwrap_or_default()
    };
    let int = |i: usize| a.get(i).and_then(JsValue::as_number).unwrap_or_default() as usize;
    let input = |i: usize, ctx: &mut Context| encoding::bytes(a.get(i).ok_or_else(illegal)?, ctx);
    let op = str_at(0);
    let (digest, hmac, kdf, hkdf) = match str_at(1).as_str() {
        "SHA-1" => (
            &digest::SHA1_FOR_LEGACY_USE_ONLY,
            hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
            pbkdf2::PBKDF2_HMAC_SHA1,
            hkdf::HKDF_SHA1_FOR_LEGACY_USE_ONLY,
        ),
        "SHA-384" => (
            &digest::SHA384,
            hmac::HMAC_SHA384,
            pbkdf2::PBKDF2_HMAC_SHA384,
            hkdf::HKDF_SHA384,
        ),
        "SHA-512" => (
            &digest::SHA512,
            hmac::HMAC_SHA512,
            pbkdf2::PBKDF2_HMAC_SHA512,
            hkdf::HKDF_SHA512,
        ),
        _ => (
            &digest::SHA256,
            hmac::HMAC_SHA256,
            pbkdf2::PBKDF2_HMAC_SHA256,
            hkdf::HKDF_SHA256,
        ),
    };
    match op.as_str() {
        "digest" => {
            return buffer(
                digest::digest(digest, &input(2, ctx)?).as_ref().to_vec(),
                ctx,
            );
        }
        "raw" | "jwk" | "random" => {
            let v = match op.as_str() {
                "random" => {
                    let len = int(2);
                    if !(1..=4096).contains(&len) {
                        return Err(bad());
                    }
                    let mut v = vec![0; len];
                    getrandom::fill(&mut v).map_err(|_| bad())?;
                    v
                }
                "jwk" => {
                    if a[2].as_string().is_none_or(|s| s.len() > 5462) {
                        return Err(bad());
                    }
                    BASE64_URL_SAFE_NO_PAD
                        .decode(str_at(2))
                        .map_err(|_| error("DataError", "Invalid JWK"))?
                }
                _ => input(2, ctx)?,
            };
            if v.len() > 4096 {
                return Err(bad());
            }
            return secret(ctx, v, a[3].to_boolean());
        }
        _ => (),
    }
    let handle = a[2].as_object().ok_or_else(illegal)?;
    let key = handle.downcast_ref::<Secret>().ok_or_else(illegal)?;
    let bytes = &key.data;
    match op.as_str() {
        "size" => Ok(bytes.len().into()),
        "export" => {
            if !key.extractable {
                return Err(error("InvalidAccessError", "Key is not extractable"));
            }
            if a[3].to_boolean() {
                return Ok(JsString::from(BASE64_URL_SAFE_NO_PAD.encode(bytes)).into());
            }
            buffer(bytes.clone(), ctx)
        }
        "sign" | "verify" => {
            let k = hmac::Key::new(hmac, bytes);
            let data = input(3, ctx)?;
            if op == "verify" {
                return Ok(hmac::verify(&k, &data, &input(4, ctx)?).is_ok().into());
            }
            buffer(hmac::sign(&k, &data).as_ref().to_vec(), ctx)
        }
        "encrypt" | "decrypt" => {
            let mut data = input(3, ctx)?;
            let iv = aead::Nonce::try_assume_unique_for_key(&input(4, ctx)?).map_err(|_| bad())?;
            let aad = aead::Aad::from(input(5, ctx)?);
            let alg = match bytes.len() {
                16 => &aead::AES_128_GCM,
                32 => &aead::AES_256_GCM,
                _ => return Err(bad()),
            };
            let k = aead::LessSafeKey::new(aead::UnboundKey::new(alg, bytes).map_err(|_| bad())?);
            if op == "encrypt" {
                k.seal_in_place_append_tag(iv, aad, &mut data)
                    .map_err(|_| bad())?
            } else {
                let n = k
                    .open_in_place(iv, aad, &mut data)
                    .map_err(|_| bad())?
                    .len();
                data.truncate(n)
            }
            buffer(data, ctx)
        }
        "PBKDF2" | "HKDF" => {
            let salt = input(3, ctx)?;
            let len = int(5);
            if salt.len() > 4096 || !(1..=512).contains(&len) {
                return Err(bad());
            }
            let mut out = vec![0; len];
            if op == "HKDF" {
                let info = input(4, ctx)?;
                if info.len() > 4096 {
                    return Err(bad());
                }
                hkdf::Salt::new(hkdf, &salt)
                    .extract(bytes)
                    .expand(&[&info], Length(len))
                    .and_then(|key| key.fill(&mut out))
                    .map_err(|_| bad())?;
            } else {
                let rounds = int(4);
                if rounds > 100_000 || rounds * len.div_ceil(digest.output_len()) > 200_000 {
                    return Err(bad());
                }
                let rounds = NonZeroU32::new(rounds as u32).ok_or_else(bad)?;
                pbkdf2::derive(kdf, rounds, &salt, bytes, &mut out);
            }
            if a[7].to_boolean() {
                secret(ctx, out, a[6].to_boolean())
            } else {
                buffer(out, ctx)
            }
        }
        _ => Err(illegal()),
    }
}
pub(in crate::dom) static SUBTLE: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("subtle.js"),
    hooks: &[run],
};

/// Called only for a secure document. `subtle` answers for the original crypto object, even if the
/// global is later replaced. The getter and both constructors share a single install.
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    use boa_engine::{js_string, property::PropertyDescriptor};

    ctx.insert_data(Usage(Rc::default()));
    let global = ctx.global_object();
    let crypto = global
        .get(js_string!("crypto"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let ensure = super::Lazy::of(ctx)?.defer(
        ctx,
        &SUBTLE,
        &[
            (&global, "CryptoKey", super::lazy::HIDDEN),
            (&global, "SubtleCrypto", super::lazy::HIDDEN),
        ],
    )?;
    let captured = (crypto, ensure);
    let get = NativeFunction::from_copy_closure_with_captures(
        |this, _, (crypto, ensure): &(JsObject, JsObject), ctx| {
            if !this
                .as_object()
                .is_some_and(|o| JsObject::equals(&o, crypto))
            {
                return Err(illegal());
            }
            ensure.call(&JsValue::undefined(), &[], ctx)
        },
        captured,
    );
    let get = FunctionObjectBuilder::new(ctx.realm(), get)
        .name(js_string!("get subtle"))
        .build();
    super::super::prototype(ctx, "Crypto")?.define_property_or_throw(
        js_string!("subtle"),
        PropertyDescriptor::builder()
            .get(get)
            .enumerable(true)
            .configurable(true),
        ctx,
    )?;
    Ok(())
}
