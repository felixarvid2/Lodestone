//! Ed25519 and X25519: keys of 32 bytes each way, encoded as in RFC 8410.
use crate::{Error, Result, fixed};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rsa::pkcs8::{ObjectIdentifier, PrivateKeyInfoRef, SubjectPublicKeyInfoRef, der::Decode};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

/// The last byte of the object identifier 1.3.101.x.
pub type Curve = u8;
pub const X25519: Curve = 110;
pub const ED25519: Curve = 112;

fn is(oid: ObjectIdentifier, curve: Curve) -> bool {
    oid.as_bytes() == [0x2b, 0x65, curve]
}

pub fn spki(curve: Curve, key: &[u8; 32]) -> Vec<u8> {
    let mut der = vec![0x30, 42, 0x30, 5, 6, 3, 0x2b, 0x65, curve, 3, 33, 0];
    der.extend(key);
    der
}

pub fn from_spki(curve: Curve, der: &[u8]) -> Result<[u8; 32]> {
    let info = SubjectPublicKeyInfoRef::from_der(der).map_err(|_| Error::Data)?;
    if !is(info.algorithm.oid, curve) || info.algorithm.parameters.is_some() {
        return Err(Error::Data);
    }
    fixed(info.subject_public_key.as_bytes().ok_or(Error::Data)?)
}

pub fn pkcs8(curve: Curve, key: &[u8; 32]) -> Zeroizing<Vec<u8>> {
    let mut der = Zeroizing::new(Vec::with_capacity(48));
    der.extend([
        0x30, 46, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, curve, 4, 34, 4, 32,
    ]);
    der.extend(key);
    der
}

pub fn from_pkcs8(curve: Curve, der: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    let info = PrivateKeyInfoRef::from_der(der).map_err(|_| Error::Data)?;
    if !is(info.algorithm.oid, curve) || info.algorithm.parameters.is_some() {
        return Err(Error::Data);
    }
    // The key is an octet string within the octet string.
    match info.private_key.as_bytes() {
        [4, 32, key @ ..] => fixed(key).map(Zeroizing::new),
        _ => Err(Error::Data),
    }
}

pub fn ed_public(key: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(key).verifying_key().to_bytes()
}

pub fn sign(key: &[u8; 32], data: &[u8]) -> Vec<u8> {
    SigningKey::from_bytes(key).sign(data).to_bytes().to_vec()
}

/// Wrong too for a key or an `R` of small order, for which one signature fits many messages.
pub fn verify(key: &[u8; 32], data: &[u8], signature: &[u8]) -> bool {
    let (Ok(key), Ok(signature)) = (
        VerifyingKey::from_bytes(key),
        Signature::from_slice(signature),
    ) else {
        return false;
    };
    key.verify_strict(data, &signature).is_ok()
}

pub fn x_public(key: &[u8; 32]) -> [u8; 32] {
    PublicKey::from(&StaticSecret::from(*key)).to_bytes()
}

pub fn agree(key: &[u8; 32], public: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>> {
    let shared = StaticSecret::from(*key).diffie_hellman(&PublicKey::from(*public));
    // A public key of small order gives zero whatever the private key is.
    if !shared.was_contributory() {
        return Err(Error::Operation);
    }
    Ok(Zeroizing::new(shared.to_bytes().to_vec()))
}
