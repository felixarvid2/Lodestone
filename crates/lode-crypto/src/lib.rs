//! The algorithms of the Web Cryptography API, without JavaScript: keys with their encodings,
//! signatures, key agreement, RSA and AES. Hashes, HMAC and the derivations from a password or a
//! secret are `ring`'s; see decision D35 for the libraries behind the rest.
//!
//! Everything here takes bytes a page chose. A function answers with [`Error`]; it does not panic.

mod aes;
mod curves;
mod okp;
mod rsa;

pub use aes::{Mode, unwrap, wrap};
pub use curves::Curve;
use zeroize::Zeroizing;

/// Why an operation failed. The page learns no more than the kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The key material is malformed, or it is for something else.
    Data,
    /// The operation could not be done with this key and these parameters.
    Operation,
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}
impl Hash {
    fn of(self, data: &[u8]) -> ring::digest::Digest {
        use ring::digest as d;
        let algorithm = match self {
            Hash::Sha1 => &d::SHA1_FOR_LEGACY_USE_ONLY,
            Hash::Sha256 => &d::SHA256,
            Hash::Sha384 => &d::SHA384,
            Hash::Sha512 => &d::SHA512,
        };
        d::digest(algorithm, data)
    }
}

/// What a key pair is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Rsa,
    Ec(Curve),
    Ed25519,
    X25519,
}

/// One half of a key pair.
#[derive(Clone)]
pub struct Key(Material);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_private() {
            "Key(private)"
        } else {
            "Key(public)"
        })
    }
}

#[derive(Clone)]
enum Material {
    RsaPublic(Box<::rsa::PublicKey>),
    RsaPrivate(Box<::rsa::PrivateKey>),
    EcPublic(curves::Public),
    EcPrivate(curves::Private),
    /// The bytes as they came: Web Crypto takes a public key that is no point of the curve, and a
    /// signature by it is wrong.
    EdPublic([u8; 32]),
    EdPrivate(Zeroizing<[u8; 32]>),
    XPublic([u8; 32]),
    XPrivate(Zeroizing<[u8; 32]>),
}

/// The integers and coordinates of a JSON Web Key, as big-endian bytes.
#[derive(Default)]
pub struct Parts {
    pub n: Option<Vec<u8>>,
    pub e: Option<Vec<u8>>,
    pub d: Option<Zeroizing<Vec<u8>>>,
    pub p: Option<Zeroizing<Vec<u8>>>,
    pub q: Option<Zeroizing<Vec<u8>>>,
    pub dp: Option<Zeroizing<Vec<u8>>>,
    pub dq: Option<Zeroizing<Vec<u8>>>,
    pub qi: Option<Zeroizing<Vec<u8>>>,
    pub x: Option<Vec<u8>>,
    pub y: Option<Vec<u8>>,
}

impl std::fmt::Debug for Parts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Parts")
    }
}

impl Key {
    /// A new private key. RSA keys come from [`Key::generate_rsa`].
    pub fn generate(kind: Kind) -> Result<Key> {
        Ok(Key(match kind {
            Kind::Rsa => return Err(Error::Operation),
            Kind::Ec(curve) => Material::EcPrivate(curves::Private::generate(curve)?),
            Kind::Ed25519 => Material::EdPrivate(random()?),
            Kind::X25519 => Material::XPrivate(random()?),
        }))
    }

    pub fn generate_rsa(bits: usize, exponent: &[u8]) -> Result<Key> {
        rsa::generate(bits, exponent).map(|k| Key(Material::RsaPrivate(Box::new(k))))
    }

    pub fn is_private(&self) -> bool {
        use Material::*;
        matches!(
            self.0,
            RsaPrivate(_) | EcPrivate(_) | EdPrivate(_) | XPrivate(_)
        )
    }

    /// The public half. A public key is its own.
    pub fn public(&self) -> Key {
        Key(match &self.0 {
            Material::RsaPrivate(k) => Material::RsaPublic(Box::new(k.to_public_key())),
            Material::EcPrivate(k) => Material::EcPublic(k.public()),
            Material::EdPrivate(k) => Material::EdPublic(okp::ed_public(k)),
            Material::XPrivate(k) => Material::XPublic(okp::x_public(k)),
            public => public.clone(),
        })
    }

    pub fn from_spki(kind: Kind, der: &[u8]) -> Result<Key> {
        Ok(Key(match kind {
            Kind::Rsa => Material::RsaPublic(Box::new(rsa::from_spki(der)?)),
            Kind::Ec(curve) => Material::EcPublic(curves::Public::from_spki(curve, der)?),
            Kind::Ed25519 => Material::EdPublic(okp::from_spki(okp::ED25519, der)?),
            Kind::X25519 => Material::XPublic(okp::from_spki(okp::X25519, der)?),
        }))
    }

    pub fn from_pkcs8(kind: Kind, der: &[u8]) -> Result<Key> {
        Ok(Key(match kind {
            Kind::Rsa => Material::RsaPrivate(Box::new(rsa::from_pkcs8(der)?)),
            Kind::Ec(curve) => Material::EcPrivate(curves::Private::from_pkcs8(curve, der)?),
            Kind::Ed25519 => Material::EdPrivate(okp::from_pkcs8(okp::ED25519, der)?),
            Kind::X25519 => Material::XPrivate(okp::from_pkcs8(okp::X25519, der)?),
        }))
    }

    /// A public key as a bare point.
    pub fn from_raw(kind: Kind, bytes: &[u8]) -> Result<Key> {
        Ok(Key(match kind {
            Kind::Rsa => return Err(Error::Data),
            Kind::Ec(curve) => Material::EcPublic(curves::Public::from_point(curve, bytes)?),
            Kind::Ed25519 => Material::EdPublic(fixed(bytes)?),
            Kind::X25519 => Material::XPublic(fixed(bytes)?),
        }))
    }

    /// Private if there is a `d`.
    pub fn from_parts(kind: Kind, parts: &Parts) -> Result<Key> {
        let okp = || -> Result<_> {
            let public = fixed(parts.x.as_deref().ok_or(Error::Data)?)?;
            let private = parts.d.as_ref().map(|d| fixed(d).map(Zeroizing::new));
            Ok((public, private.transpose()?))
        };
        Ok(Key(match kind {
            Kind::Rsa if parts.d.is_some() => {
                Material::RsaPrivate(Box::new(rsa::private_from_parts(parts)?))
            }
            Kind::Rsa => Material::RsaPublic(Box::new(rsa::public_from_parts(parts)?)),
            Kind::Ec(curve) => {
                let (Some(x), Some(y)) = (&parts.x, &parts.y) else {
                    return Err(Error::Data);
                };
                let public = curves::Public::from_coordinates(curve, x, y)?;
                match &parts.d {
                    Some(d) => Material::EcPrivate(curves::Private::from_scalar(d, &public)?),
                    None => Material::EcPublic(public),
                }
            }
            Kind::Ed25519 => match okp()? {
                (public, Some(d)) if okp::ed_public(&d) == public => Material::EdPrivate(d),
                (public, None) => Material::EdPublic(public),
                _ => return Err(Error::Data),
            },
            Kind::X25519 => match okp()? {
                (public, Some(d)) if okp::x_public(&d) == public => Material::XPrivate(d),
                (public, None) => Material::XPublic(public),
                _ => return Err(Error::Data),
            },
        }))
    }

    /// The `SubjectPublicKeyInfo` of a public key.
    pub fn spki(&self) -> Result<Vec<u8>> {
        match &self.0 {
            Material::RsaPublic(k) => rsa::spki(k),
            Material::EcPublic(k) => k.spki(),
            Material::EdPublic(k) => Ok(okp::spki(okp::ED25519, k)),
            Material::XPublic(k) => Ok(okp::spki(okp::X25519, k)),
            _ => Err(Error::Operation),
        }
    }

    /// The `PrivateKeyInfo` of a private key.
    pub fn pkcs8(&self) -> Result<Zeroizing<Vec<u8>>> {
        match &self.0 {
            Material::RsaPrivate(k) => rsa::pkcs8(k),
            Material::EcPrivate(k) => k.pkcs8(),
            Material::EdPrivate(k) => Ok(okp::pkcs8(okp::ED25519, k)),
            Material::XPrivate(k) => Ok(okp::pkcs8(okp::X25519, k)),
            _ => Err(Error::Operation),
        }
    }

    /// The bare point of a public key.
    pub fn raw(&self) -> Result<Vec<u8>> {
        match &self.0 {
            Material::EcPublic(k) => Ok(k.point()),
            Material::EdPublic(k) | Material::XPublic(k) => Ok(k.to_vec()),
            _ => Err(Error::Operation),
        }
    }

    pub fn parts(&self) -> Result<Parts> {
        let okp = |x: [u8; 32], d: Option<&Zeroizing<[u8; 32]>>| Parts {
            x: Some(x.to_vec()),
            d: d.map(|d| Zeroizing::new(d.to_vec())),
            ..Parts::default()
        };
        Ok(match &self.0 {
            Material::RsaPublic(k) => rsa::public_parts(&**k),
            Material::RsaPrivate(k) => rsa::private_parts(k)?,
            Material::EcPublic(k) => k.parts(),
            Material::EcPrivate(k) => k.parts(),
            Material::EdPublic(x) | Material::XPublic(x) => okp(*x, None),
            Material::EdPrivate(d) => okp(okp::ed_public(d), Some(d)),
            Material::XPrivate(d) => okp(okp::x_public(d), Some(d)),
        })
    }

    /// The length of an RSA key's modulus in bits, and its public exponent.
    pub fn modulus(&self) -> Option<(usize, Vec<u8>)> {
        match &self.0 {
            Material::RsaPublic(k) => Some(rsa::modulus(&**k)),
            Material::RsaPrivate(k) => Some(rsa::modulus(&**k)),
            _ => None,
        }
    }

    /// ECDSA over the hash of `data`, as `r` and `s` one after the other.
    pub fn sign_ecdsa(&self, hash: Hash, data: &[u8]) -> Result<Vec<u8>> {
        match &self.0 {
            Material::EcPrivate(k) => k.sign(hash.of(data).as_ref()),
            _ => Err(Error::Operation),
        }
    }
    pub fn verify_ecdsa(&self, hash: Hash, data: &[u8], signature: &[u8]) -> Result<bool> {
        match &self.0 {
            Material::EcPublic(k) => Ok(k.verify(hash.of(data).as_ref(), signature)),
            _ => Err(Error::Operation),
        }
    }

    pub fn sign_ed25519(&self, data: &[u8]) -> Result<Vec<u8>> {
        match &self.0 {
            Material::EdPrivate(k) => Ok(okp::sign(k, data)),
            _ => Err(Error::Operation),
        }
    }
    pub fn verify_ed25519(&self, data: &[u8], signature: &[u8]) -> Result<bool> {
        match &self.0 {
            Material::EdPublic(k) => Ok(okp::verify(k, data, signature)),
            _ => Err(Error::Operation),
        }
    }

    /// RSASSA-PKCS1-v1_5, or RSA-PSS with a salt of `salt` bytes.
    pub fn sign_rsa(&self, hash: Hash, salt: Option<usize>, data: &[u8]) -> Result<Vec<u8>> {
        match &self.0 {
            Material::RsaPrivate(k) => rsa::sign(k, hash, salt, hash.of(data).as_ref()),
            _ => Err(Error::Operation),
        }
    }
    pub fn verify_rsa(
        &self,
        hash: Hash,
        salt: Option<usize>,
        data: &[u8],
        signature: &[u8],
    ) -> Result<bool> {
        match &self.0 {
            Material::RsaPublic(k) => Ok(rsa::verify(
                k,
                hash,
                salt,
                hash.of(data).as_ref(),
                signature,
            )),
            _ => Err(Error::Operation),
        }
    }

    pub fn encrypt_oaep(&self, hash: Hash, label: &[u8], data: &[u8]) -> Result<Vec<u8>> {
        match &self.0 {
            Material::RsaPublic(k) => rsa::encrypt(k, hash, label, data),
            _ => Err(Error::Operation),
        }
    }
    pub fn decrypt_oaep(&self, hash: Hash, label: &[u8], data: &[u8]) -> Result<Vec<u8>> {
        match &self.0 {
            Material::RsaPrivate(k) => rsa::decrypt(k, hash, label, data),
            _ => Err(Error::Operation),
        }
    }

    /// The secret that this private key shares with the owner of `public`: ECDH or X25519.
    pub fn agree(&self, public: &Key) -> Result<Zeroizing<Vec<u8>>> {
        match (&self.0, &public.0) {
            (Material::EcPrivate(k), Material::EcPublic(p)) => k.agree(p),
            (Material::XPrivate(k), Material::XPublic(p)) => okp::agree(k, p),
            _ => Err(Error::Operation),
        }
    }
}

fn random<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut bytes = Zeroizing::new([0; N]);
    getrandom::fill(&mut bytes[..]).map_err(|_| Error::Operation)?;
    Ok(bytes)
}

fn fixed(bytes: &[u8]) -> Result<[u8; 32]> {
    bytes.try_into().map_err(|_| Error::Data)
}
