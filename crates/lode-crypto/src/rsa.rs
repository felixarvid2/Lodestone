//! RSASSA-PKCS1-v1_5, RSA-PSS and RSA-OAEP. Operations with a private key are blinded.
use crate::{Error, Hash, Parts, Result};
use getrandom::SysRng;
use rsa::{
    BoxedUint, Oaep, Pkcs1v15Sign, PrivateKey, Pss, PublicKey,
    pkcs1::{RsaPrivateKey, UintRef},
    pkcs8::{
        DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, PrivateKeyInfoRef,
        SubjectPublicKeyInfoRef, der::Decode,
    },
    traits::{PrivateKeyParts, PublicKeyParts},
};
use zeroize::Zeroizing;

/// The longest modulus a page may have made: above it the search for primes takes seconds.
const MAX_GENERATED: usize = 4096;
/// rsaEncryption, 1.2.840.113549.1.1.1. Web Crypto takes no other identifier.
const RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1];

fn trim(bytes: &[u8]) -> &[u8] {
    let zeros = bytes.iter().take_while(|b| **b == 0).count();
    &bytes[zeros..]
}

fn number(bytes: &[u8]) -> Result<BoxedUint> {
    let bytes = trim(bytes);
    if bytes.is_empty() || bytes.len() > PublicKey::MAX_SIZE / 8 {
        return Err(Error::Data);
    }
    BoxedUint::from_be_slice(bytes, bytes.len() as u32 * 8).map_err(|_| Error::Data)
}

fn secret(n: &BoxedUint) -> Zeroizing<Vec<u8>> {
    let bytes = Zeroizing::new(n.to_be_bytes());
    Zeroizing::new(trim(&bytes).to_vec())
}

pub fn generate(bits: usize, exponent: &[u8]) -> Result<PrivateKey> {
    let e = trim(exponent);
    // The search for primes would never end for an exponent that is even or 1.
    if !(PublicKey::MIN_SIZE..=MAX_GENERATED).contains(&bits)
        || !bits.is_multiple_of(8)
        || e.len() > 4
        || e.last().is_none_or(|b| b % 2 == 0)
        || e == [1]
    {
        return Err(Error::Operation);
    }
    let e = number(e).map_err(|_| Error::Operation)?;
    PrivateKey::new_with_exp(&mut SysRng, bits, e).map_err(|_| Error::Operation)
}

pub fn from_spki(der: &[u8]) -> Result<PublicKey> {
    let info = SubjectPublicKeyInfoRef::from_der(der).map_err(|_| Error::Data)?;
    if info.algorithm.oid.as_bytes() != RSA_ENCRYPTION {
        return Err(Error::Data);
    }
    PublicKey::from_public_key_der(der).map_err(|_| Error::Data)
}

pub fn from_pkcs8(der: &[u8]) -> Result<PrivateKey> {
    let info = PrivateKeyInfoRef::from_der(der).map_err(|_| Error::Data)?;
    if info.algorithm.oid.as_bytes() != RSA_ENCRYPTION {
        return Err(Error::Data);
    }
    // The library checks a key of any size, which could take hours for one that a page made up.
    let key = RsaPrivateKey::try_from(info.private_key.as_bytes()).map_err(|_| Error::Data)?;
    let long = |n: UintRef<'_>| n.as_bytes().len() > PublicKey::MAX_SIZE / 8;
    if [
        key.modulus,
        key.public_exponent,
        key.private_exponent,
        key.prime1,
        key.prime2,
        key.exponent1,
        key.exponent2,
        key.coefficient,
    ]
    .into_iter()
    .any(long)
        || key.other_prime_infos.is_some()
    {
        return Err(Error::Data);
    }
    PrivateKey::from_pkcs8_der(der).map_err(|_| Error::Data)
}

pub fn spki(key: &PublicKey) -> Result<Vec<u8>> {
    let der = key.to_public_key_der().map_err(|_| Error::Operation)?;
    Ok(der.into_vec())
}

pub fn pkcs8(key: &PrivateKey) -> Result<Zeroizing<Vec<u8>>> {
    let der = key.to_pkcs8_der().map_err(|_| Error::Operation)?;
    Ok(der.to_bytes())
}

pub fn public_from_parts(parts: &Parts) -> Result<PublicKey> {
    let (Some(n), Some(e)) = (&parts.n, &parts.e) else {
        return Err(Error::Data);
    };
    PublicKey::new(number(n)?, number(e)?).map_err(|_| Error::Data)
}

pub fn private_from_parts(parts: &Parts) -> Result<PrivateKey> {
    let public = public_from_parts(parts)?;
    let d = number(parts.d.as_ref().ok_or(Error::Data)?)?;
    // Either `d` alone, or everything.
    let rest = [&parts.p, &parts.q, &parts.dp, &parts.dq, &parts.qi];
    let given = rest.iter().filter(|part| part.is_some()).count();
    let primes = match (given, &parts.p, &parts.q) {
        (0, ..) => Vec::new(),
        (5, Some(p), Some(q)) => vec![number(p)?, number(q)?],
        _ => return Err(Error::Data),
    };
    let n = public.n().as_ref().clone();
    let key =
        PrivateKey::from_components(n, public.e().clone(), d, primes).map_err(|_| Error::Data)?;
    if given == 5 {
        let own = private_parts(&key)?;
        let same = |a: &Option<Zeroizing<Vec<u8>>>, b: &Option<Zeroizing<Vec<u8>>>| {
            a.as_ref().map(|a| trim(a)) == b.as_ref().map(|b| trim(b))
        };
        if !same(&own.dp, &parts.dp) || !same(&own.dq, &parts.dq) || !same(&own.qi, &parts.qi) {
            return Err(Error::Data);
        }
    }
    Ok(key)
}

pub fn modulus(key: &impl PublicKeyParts) -> (usize, Vec<u8>) {
    (
        key.n().bit_width_vartime() as usize,
        trim(&key.e().to_be_bytes()).to_vec(),
    )
}

pub fn public_parts(key: &impl PublicKeyParts) -> Parts {
    Parts {
        n: Some(trim(&key.n().to_be_bytes()).to_vec()),
        e: Some(trim(&key.e().to_be_bytes()).to_vec()),
        ..Parts::default()
    }
}

pub fn private_parts(key: &PrivateKey) -> Result<Parts> {
    let [p, q] = key.primes() else {
        return Err(Error::Operation);
    };
    let qi = key.crt_coefficient().ok_or(Error::Operation)?;
    Ok(Parts {
        d: Some(secret(key.d())),
        p: Some(secret(p)),
        q: Some(secret(q)),
        dp: Some(secret(key.dp().ok_or(Error::Operation)?)),
        dq: Some(secret(key.dq().ok_or(Error::Operation)?)),
        qi: Some(secret(&qi)),
        ..public_parts(key)
    })
}

/// Runs `$body` with `$d` as the type of `$hash`.
macro_rules! with {
    ($hash:expr, $d:ident => $body:expr) => {
        match $hash {
            Hash::Sha1 => {
                type $d = sha1::Sha1;
                $body
            }
            Hash::Sha256 => {
                type $d = sha2::Sha256;
                $body
            }
            Hash::Sha384 => {
                type $d = sha2::Sha384;
                $body
            }
            Hash::Sha512 => {
                type $d = sha2::Sha512;
                $body
            }
        }
    };
}

pub fn sign(key: &PrivateKey, hash: Hash, salt: Option<usize>, digest: &[u8]) -> Result<Vec<u8>> {
    let rng = &mut SysRng;
    // Too long a salt is an error of the padding, but not before it has been drawn.
    if salt.is_some_and(|salt| salt > key.size()) {
        return Err(Error::Operation);
    }
    with!(hash, D => match salt {
        None => key.sign_with_rng(rng, Pkcs1v15Sign::new::<D>(), digest),
        Some(salt) => key.sign_with_rng(rng, Pss::<D>::new_with_salt(salt), digest),
    })
    .map_err(|_| Error::Operation)
}

pub fn verify(
    key: &PublicKey,
    hash: Hash,
    salt: Option<usize>,
    digest: &[u8],
    signature: &[u8],
) -> bool {
    if salt.is_some_and(|salt| salt > key.size()) {
        return false;
    }
    with!(hash, D => match salt {
        None => key.verify(Pkcs1v15Sign::new::<D>(), digest, signature),
        Some(salt) => key.verify(Pss::<D>::new_with_salt(salt), digest, signature),
    })
    .is_ok()
}

pub fn encrypt(key: &PublicKey, hash: Hash, label: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    with!(hash, D => key.encrypt(&mut SysRng, Oaep::<D>::new_with_label(label), data))
        .map_err(|_| Error::Operation)
}

pub fn decrypt(key: &PrivateKey, hash: Hash, label: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    with!(hash, D => key.decrypt_blinded(&mut SysRng, Oaep::<D>::new_with_label(label), data))
        .map_err(|_| Error::Operation)
}
