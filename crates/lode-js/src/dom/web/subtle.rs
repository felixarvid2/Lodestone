//! The key material and the operations of `crypto.subtle`. Secret bytes live only in opaque handles
//! of one realm. The bootstrap (`subtle.js`) binds the algorithm and the usages to each handle
//! before it exposes a CryptoKey.
use super::{encoding, errors, exception_proto, illegal};
use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD};
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsValue, NativeFunction,
    object::{
        FunctionObjectBuilder,
        builtins::{JsArray, JsArrayBuffer},
    },
};
use boa_gc::{Finalize, Trace};
use lode_crypto::{Curve, Error, Hash, Key, Kind, Mode, Parts};
use ring::{digest, hkdf, hmac, pbkdf2};
use std::{cell::Cell, num::NonZeroU32, rc::Rc, sync::Arc};
use zeroize::Zeroizing;

/// How many keys a realm may hold at a time.
const MAX_KEYS: usize = 4096;
/// The longest secret key, salt and info in bytes.
const MAX_BYTES: usize = 4096;
/// The most rounds of PBKDF2 in one call, over all blocks of its output: one to two seconds.
const MAX_ROUNDS: usize = 2_000_000;

struct Usage(Rc<Cell<usize>>);

/// How many bytes HKDF is asked for.
struct Length(usize);
impl hkdf::KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

/// The material of a key. Copies of the key share it, also between threads.
pub(in crate::dom) struct Held {
    material: Material,
    extractable: bool,
}
impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}
impl Held {
    /// About how many bytes it keeps, for the limits of a structured clone.
    pub(in crate::dom) fn size(&self) -> usize {
        match &self.material {
            Material::Secret(bytes) => bytes.len(),
            // A private RSA key has its numbers and what makes counting with them fast.
            Material::Half(key) => key.modulus().map_or(512, |(bits, _)| bits / 8 * 12),
        }
    }
}
enum Material {
    Secret(Zeroizing<Vec<u8>>),
    Half(Key),
}

#[derive(JsData, Trace)]
struct Handle {
    #[unsafe_ignore_trace]
    held: Arc<Held>,
    #[unsafe_ignore_trace]
    used: Rc<Cell<usize>>,
}
impl Finalize for Handle {
    fn finalize(&self) {
        self.used.set(self.used.get().saturating_sub(1))
    }
}

/// What the handle `o` holds, for a structured clone.
pub(in crate::dom) fn held(o: &JsObject) -> Option<Arc<Held>> {
    Some(o.downcast_ref::<Handle>()?.held.clone())
}

/// A handle in this realm.
pub(in crate::dom) fn handle(held: Arc<Held>, ctx: &mut Context) -> JsResult<JsObject> {
    let used = ctx.get_data::<Usage>().ok_or_else(illegal)?.0.clone();
    if used.get() >= MAX_KEYS {
        // Handles of keys that the page dropped count until they are collected.
        ctx.collect_garbage();
        if used.get() >= MAX_KEYS {
            let proto = exception_proto(ctx)?;
            let message = "Too many keys";
            return Err(errors::exception(&proto, "QuotaExceededError", message));
        }
    }
    used.set(used.get() + 1);
    Ok(JsObject::from_proto_and_data(None, Handle { held, used }))
}

/// Keeps the first `bits` bits.
fn cut(bytes: &mut Vec<u8>, bits: usize) {
    bytes.truncate(bits.div_ceil(8));
    if let (Some(last), rest @ 1..) = (bytes.last_mut(), bits % 8) {
        *last &= 0xff << (8 - rest);
    }
}

fn hash_of(name: &str) -> Hash {
    match name {
        "SHA-1" => Hash::Sha1,
        "SHA-384" => Hash::Sha384,
        "SHA-512" => Hash::Sha512,
        _ => Hash::Sha256,
    }
}

/// `ring`'s algorithms with one hash.
struct Ring {
    digest: &'static digest::Algorithm,
    hmac: hmac::Algorithm,
    pbkdf2: pbkdf2::Algorithm,
    hkdf: hkdf::Algorithm,
}
fn ring_of(name: &str) -> Ring {
    match hash_of(name) {
        Hash::Sha1 => Ring {
            digest: &digest::SHA1_FOR_LEGACY_USE_ONLY,
            hmac: hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
            pbkdf2: pbkdf2::PBKDF2_HMAC_SHA1,
            hkdf: hkdf::HKDF_SHA1_FOR_LEGACY_USE_ONLY,
        },
        Hash::Sha256 => Ring {
            digest: &digest::SHA256,
            hmac: hmac::HMAC_SHA256,
            pbkdf2: pbkdf2::PBKDF2_HMAC_SHA256,
            hkdf: hkdf::HKDF_SHA256,
        },
        Hash::Sha384 => Ring {
            digest: &digest::SHA384,
            hmac: hmac::HMAC_SHA384,
            pbkdf2: pbkdf2::PBKDF2_HMAC_SHA384,
            hkdf: hkdf::HKDF_SHA384,
        },
        Hash::Sha512 => Ring {
            digest: &digest::SHA512,
            hmac: hmac::HMAC_SHA512,
            pbkdf2: pbkdf2::PBKDF2_HMAC_SHA512,
            hkdf: hkdf::HKDF_SHA512,
        },
    }
}

/// The arguments of an operation, after its name.
struct Args<'a>(&'a [JsValue]);
impl Args<'_> {
    fn given(&self, i: usize) -> Option<&JsValue> {
        self.0.get(i).filter(|v| !v.is_undefined())
    }
    fn text(&self, i: usize) -> String {
        let text = self.given(i).and_then(JsValue::as_string);
        text.map(|s| s.to_std_string_lossy()).unwrap_or_default()
    }
    fn number(&self, i: usize) -> Option<usize> {
        let n = self.given(i)?.as_number()?;
        (n >= 0.).then_some(n as usize)
    }
    fn flag(&self, i: usize) -> bool {
        self.given(i).is_some_and(JsValue::to_boolean)
    }
    /// The bytes of a buffer or view, none for an argument that is not there. A page can have
    /// detached a buffer while its other arguments were read: then it is empty.
    fn bytes(&self, i: usize, ctx: &mut Context) -> JsResult<Vec<u8>> {
        match self.given(i) {
            Some(v) => encoding::available_bytes(v, ctx),
            None => Ok(Vec::new()),
        }
    }
    fn held(&self, i: usize) -> JsResult<Arc<Held>> {
        let object = self.given(i).and_then(JsValue::as_object);
        object.as_ref().and_then(held).ok_or_else(illegal)
    }
    /// A member of a JSON Web Key.
    fn part(&self, i: usize) -> Result<Option<Zeroizing<Vec<u8>>>, Error> {
        let Some(text) = self.given(i).and_then(JsValue::as_string) else {
            return Ok(None);
        };
        // The longest RSA number has 8192 bits.
        if text.len() > 1400 {
            return Err(Error::Data);
        }
        decode(&text.to_std_string_lossy()).map(Some)
    }
    fn kind(&self, i: usize) -> Result<Kind, Error> {
        Ok(match self.text(i).as_str() {
            "RSA" => Kind::Rsa,
            "P-256" => Kind::Ec(Curve::P256),
            "P-384" => Kind::Ec(Curve::P384),
            "P-521" => Kind::Ec(Curve::P521),
            "Ed25519" => Kind::Ed25519,
            "X25519" => Kind::X25519,
            _ => return Err(Error::Operation),
        })
    }
}

fn decode(text: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
    let bytes = BASE64_URL_SAFE_NO_PAD.decode(text);
    bytes.map(Zeroizing::new).map_err(|_| Error::Data)
}

/// What an operation gives back.
enum Out {
    Bytes(Vec<u8>),
    Key(Material, bool),
    Value(JsValue),
    /// A private key, whether it is extractable, and its public half.
    Pair(Key, bool),
    /// The members of a JSON Web Key.
    Texts(Vec<Option<Zeroizing<Vec<u8>>>>),
}

fn run(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let op = a.first().and_then(JsValue::as_string).ok_or_else(illegal)?;
    let args = Args(&a[1..]);
    let out = match operate(&op.to_std_string_lossy(), &args, ctx)? {
        Ok(out) => out,
        Err(error) => {
            let (name, message) = match error {
                Error::Data => ("DataError", "The key data is invalid"),
                Error::Operation => (
                    "OperationError",
                    "Invalid parameters, authentication failure or operation limit",
                ),
            };
            return Err(errors::exception(&exception_proto(ctx)?, name, message));
        }
    };
    let key = |material, extractable, ctx: &mut Context| -> JsResult<JsValue> {
        let held = Held {
            material,
            extractable,
        };
        Ok(handle(Arc::new(held), ctx)?.into())
    };
    Ok(match out {
        Out::Bytes(bytes) => JsArrayBuffer::from_bytes(&bytes, ctx)?.into(),
        Out::Value(value) => value,
        Out::Key(material, extractable) => key(material, extractable, ctx)?,
        Out::Pair(private, extractable) => {
            let public = key(Material::Half(private.public()), true, ctx)?;
            let private = key(Material::Half(private), extractable, ctx)?;
            JsArray::from_iter([private, public], ctx).into()
        }
        Out::Texts(texts) => {
            let texts = texts.into_iter().map(|bytes| match bytes {
                Some(bytes) => JsString::from(BASE64_URL_SAFE_NO_PAD.encode(&*bytes)).into(),
                None => JsValue::undefined(),
            });
            JsArray::from_iter(texts, ctx).into()
        }
    })
}

/// The operations that take no key, and those that make one.
fn operate(op: &str, a: &Args, ctx: &mut Context) -> JsResult<Result<Out, Error>> {
    let secret = |bytes: Zeroizing<Vec<u8>>, extractable| {
        if bytes.len() > MAX_BYTES {
            return Err(Error::Operation);
        }
        Ok(Out::Key(Material::Secret(bytes), extractable))
    };
    Ok(match op {
        // Whether the argument is a BufferSource.
        "buffer" => Ok(Out::Value(
            a.given(0).is_some_and(encoding::is_buffer).into(),
        )),
        "copy" => Ok(Out::Bytes(a.bytes(0, ctx)?)),
        "encode" => Ok(Out::Bytes(a.text(0).into_bytes())),
        "decode" => match String::from_utf8(a.bytes(0, ctx)?) {
            Ok(text) => Ok(Out::Value(JsString::from(text).into())),
            Err(_) => Err(Error::Data),
        },
        "digest" => {
            let data = a.bytes(1, ctx)?;
            let digest = digest::digest(ring_of(&a.text(0)).digest, &data);
            Ok(Out::Bytes(digest.as_ref().to_vec()))
        }
        "random" => {
            let bits = a.number(0).unwrap_or(usize::MAX);
            if bits > MAX_BYTES * 8 {
                return Ok(Err(Error::Operation));
            }
            let mut bytes = Zeroizing::new(vec![0; bits.div_ceil(8)]);
            if getrandom::fill(&mut bytes).is_err() {
                return Ok(Err(Error::Operation));
            }
            cut(&mut bytes, bits);
            secret(bytes, a.flag(1))
        }
        "raw" if a.given(2).is_none() => secret(Zeroizing::new(a.bytes(0, ctx)?), a.flag(1)),
        "text" => {
            let text = a.text(0);
            if text.len() > MAX_BYTES.div_ceil(3) * 4 {
                return Ok(Err(Error::Operation));
            }
            decode(&text).and_then(|bytes| secret(bytes, a.flag(1)))
        }
        "raw" | "spki" | "pkcs8" => {
            let data = Zeroizing::new(a.bytes(0, ctx)?);
            let read = match op {
                "raw" => Key::from_raw,
                "spki" => Key::from_spki,
                _ => Key::from_pkcs8,
            };
            let key = a.kind(2).and_then(|kind| read(kind, &data));
            key.map(|key| Out::Key(Material::Half(key), a.flag(1)))
        }
        "parts" => parts(a),
        "pair" => {
            let exponent = a.bytes(3, ctx)?;
            let key = a.kind(0).and_then(|kind| match kind {
                Kind::Rsa => Key::generate_rsa(a.number(2).unwrap_or(0), &exponent),
                kind => Key::generate(kind),
            });
            key.map(|key| Out::Pair(key, a.flag(1)))
        }
        _ => {
            let held = a.held(0)?;
            match &held.material {
                Material::Secret(bytes) => with_secret(op, bytes, held.extractable, a, ctx)?,
                Material::Half(key) => with_half(op, key, held.extractable, a, ctx)?,
            }
        }
    })
}

fn parts(a: &Args) -> Result<Out, Error> {
    let public = |i| Ok(a.part(i)?.map(|bytes| bytes.to_vec()));
    let parts = Parts {
        n: public(2)?,
        e: public(3)?,
        d: a.part(4)?,
        p: a.part(5)?,
        q: a.part(6)?,
        dp: a.part(7)?,
        dq: a.part(8)?,
        qi: a.part(9)?,
        x: public(10)?,
        y: public(11)?,
    };
    let key = Key::from_parts(a.kind(0)?, &parts)?;
    Ok(Out::Key(Material::Half(key), a.flag(1)))
}

fn denied(ctx: &Context) -> JsResult<boa_engine::JsError> {
    let message = "Key is not extractable";
    Ok(errors::exception(
        &exception_proto(ctx)?,
        "InvalidAccessError",
        message,
    ))
}

fn with_secret(
    op: &str,
    key: &Zeroizing<Vec<u8>>,
    extractable: bool,
    a: &Args,
    ctx: &mut Context,
) -> JsResult<Result<Out, Error>> {
    if matches!(op, "bytes" | "members") && !extractable {
        return Err(denied(ctx)?);
    }
    Ok(match op {
        "size" => Ok(Out::Value((key.len() * 8).into())),
        "bytes" => Ok(Out::Bytes(key.to_vec())),
        "members" => Ok(Out::Texts(vec![Some(key.clone())])),
        "cut" => {
            let mut key = key.clone();
            cut(&mut key, a.number(1).unwrap_or(0));
            Ok(Out::Key(Material::Secret(key), extractable))
        }
        "sign" | "verify" => {
            let key = hmac::Key::new(ring_of(&a.text(3)).hmac, key);
            let data = a.bytes(1, ctx)?;
            if op == "verify" {
                let right = hmac::verify(&key, &data, &a.bytes(5, ctx)?).is_ok();
                return Ok(Ok(Out::Value(right.into())));
            }
            Ok(Out::Bytes(hmac::sign(&key, &data).as_ref().to_vec()))
        }
        "wrap" => lode_crypto::wrap(key, &a.bytes(1, ctx)?).map(Out::Bytes),
        "unwrap" => lode_crypto::unwrap(key, &a.bytes(1, ctx)?).map(Out::Bytes),
        "encrypt" | "decrypt" => {
            let data = a.bytes(1, ctx)?;
            let (iv, aad) = (a.bytes(3, ctx)?, a.bytes(4, ctx)?);
            let length = a.number(5).unwrap_or(0) as u32;
            let mode = match a.text(2).as_str() {
                "AES-CBC" => Mode::Cbc { iv: &iv },
                "AES-CTR" => Mode::Ctr {
                    counter: &iv,
                    length,
                },
                "AES-GCM" => Mode::Gcm {
                    iv: &iv,
                    data: &aad,
                    tag: length,
                },
                _ => return Err(illegal()),
            };
            let out = if op == "encrypt" {
                mode.encrypt(key, &data)
            } else {
                mode.decrypt(key, &data)
            };
            out.map(Out::Bytes)
        }
        "HKDF" | "PBKDF2" => {
            let salt = a.bytes(2, ctx)?;
            let info = if op == "HKDF" {
                a.bytes(3, ctx)?
            } else {
                Vec::new()
            };
            if salt.len() > MAX_BYTES || info.len() > MAX_BYTES {
                return Ok(Err(Error::Operation));
            }
            let ring = ring_of(&a.text(1));
            let bits = a.number(4).unwrap_or(usize::MAX);
            let derived = if op == "HKDF" {
                expand(&ring, key, &salt, &info, bits)
            } else {
                stretch(&ring, key, &salt, a.number(3).unwrap_or(0), bits)
            };
            derived.map(|out| Out::Key(Material::Secret(out), a.flag(5)))
        }
        _ => return Err(illegal()),
    })
}

fn expand(
    ring: &Ring,
    key: &[u8],
    salt: &[u8],
    info: &[u8],
    bits: usize,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let length = bits / 8;
    if length > 255 * ring.digest.output_len() {
        return Err(Error::Operation);
    }
    let mut out = Zeroizing::new(vec![0; length]);
    hkdf::Salt::new(ring.hkdf, salt)
        .extract(key)
        .expand(&[info], Length(length))
        .and_then(|key| key.fill(&mut out))
        .map_err(|_| Error::Operation)?;
    Ok(out)
}

fn stretch(
    ring: &Ring,
    key: &[u8],
    salt: &[u8],
    rounds: usize,
    bits: usize,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let length = bits / 8;
    let blocks = length.div_ceil(ring.digest.output_len()).max(1);
    if length > 512 || rounds.saturating_mul(blocks) > MAX_ROUNDS {
        return Err(Error::Operation);
    }
    let rounds = u32::try_from(rounds).ok().and_then(NonZeroU32::new);
    let mut out = Zeroizing::new(vec![0; length]);
    if length > 0 {
        let rounds = rounds.ok_or(Error::Operation)?;
        pbkdf2::derive(ring.pbkdf2, rounds, salt, key, &mut out);
    }
    Ok(out)
}

fn with_half(
    op: &str,
    key: &Key,
    extractable: bool,
    a: &Args,
    ctx: &mut Context,
) -> JsResult<Result<Out, Error>> {
    if matches!(op, "bytes" | "der" | "members") && !extractable {
        return Err(denied(ctx)?);
    }
    Ok(match op {
        "modulus" => match key.modulus() {
            Some((bits, _)) => Ok(Out::Value(bits.into())),
            None => Err(Error::Operation),
        },
        "exponent" => match key.modulus() {
            Some((_, exponent)) => Ok(Out::Bytes(exponent)),
            None => Err(Error::Operation),
        },
        "bytes" => key.raw().map(Out::Bytes),
        "der" if key.is_private() => key.pkcs8().map(|der| Out::Bytes(der.to_vec())),
        "der" => key.spki().map(Out::Bytes),
        "members" => key.parts().map(|p| {
            let public = |bytes: Option<Vec<u8>>| bytes.map(Zeroizing::new);
            Out::Texts(vec![
                public(p.n),
                public(p.e),
                p.d,
                p.p,
                p.q,
                p.dp,
                p.dq,
                p.qi,
                public(p.x),
                public(p.y),
            ])
        }),
        "sign" => {
            let data = a.bytes(1, ctx)?;
            let hash = hash_of(&a.text(3));
            let signature = match a.text(2).as_str() {
                "ECDSA" => key.sign_ecdsa(hash, &data),
                "Ed25519" => key.sign_ed25519(&data),
                _ => key.sign_rsa(hash, a.number(4), &data),
            };
            signature.map(Out::Bytes)
        }
        "verify" => {
            let data = a.bytes(1, ctx)?;
            let signature = a.bytes(5, ctx)?;
            let hash = hash_of(&a.text(3));
            let right = match a.text(2).as_str() {
                "ECDSA" => key.verify_ecdsa(hash, &data, &signature),
                "Ed25519" => key.verify_ed25519(&data, &signature),
                _ => key.verify_rsa(hash, a.number(4), &data, &signature),
            };
            right.map(|right| Out::Value(right.into()))
        }
        // RSA-OAEP.
        "encrypt" | "decrypt" => {
            let data = a.bytes(1, ctx)?;
            let label = a.bytes(3, ctx)?;
            let hash = hash_of(&a.text(6));
            let out = if op == "encrypt" {
                key.encrypt_oaep(hash, &label, &data)
            } else {
                key.decrypt_oaep(hash, &label, &data)
            };
            out.map(Out::Bytes)
        }
        "agree" => {
            let Material::Half(public) = &a.held(1)?.material else {
                return Err(illegal());
            };
            key.agree(public).and_then(|mut shared| {
                // Without a length: all there is.
                let bits = a.number(2).unwrap_or(shared.len() * 8);
                if bits > shared.len() * 8 {
                    return Err(Error::Operation);
                }
                cut(&mut shared, bits);
                Ok(Out::Key(Material::Secret(shared), a.flag(3)))
            })
        }
        _ => return Err(illegal()),
    })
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
    let lazy = super::Lazy::of(ctx)?;
    let ensure = lazy.defer(
        ctx,
        &SUBTLE,
        &[
            (&global, "CryptoKey", super::lazy::HIDDEN),
            (&global, "SubtleCrypto", super::lazy::HIDDEN),
        ],
    )?;
    // Structured clones copy keys.
    super::super::navigation::lend(ctx, lazy.record(), "crypto", ensure.clone())?;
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
