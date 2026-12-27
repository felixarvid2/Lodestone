//! ECDSA and ECDH on the NIST curves.
use crate::{Error, Parts, Result, random};
use p256::ecdsa::signature::hazmat::{PrehashVerifier, RandomizedPrehashSigner};
use p256::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    P256,
    P384,
    P521,
}
impl Curve {
    /// How many bytes a coordinate or a private key takes.
    pub fn size(self) -> usize {
        match self {
            Curve::P256 => 32,
            Curve::P384 => 48,
            Curve::P521 => 66,
        }
    }
}

#[derive(Clone)]
pub enum Public {
    P256(p256::PublicKey),
    P384(p384::PublicKey),
    P521(p521::PublicKey),
}
#[derive(Clone)]
pub enum Private {
    P256(p256::SecretKey),
    P384(p384::SecretKey),
    P521(p521::SecretKey),
}

/// The same for the crate of each curve: `$c` is the crate and `$k` the key.
macro_rules! each {
    ($type:ident, $key:expr, |$c:ident, $k:ident| $body:expr) => {
        match $key {
            $type::P256($k) => {
                use p256 as $c;
                $body
            }
            $type::P384($k) => {
                use p384 as $c;
                $body
            }
            $type::P521($k) => {
                use p521 as $c;
                $body
            }
        }
    };
}
/// Makes a key for `$curve` from what `$body` finds with that curve's crate.
macro_rules! make {
    ($type:ident, $curve:expr, |$c:ident| $body:expr) => {
        match $curve {
            Curve::P256 => {
                use p256 as $c;
                $type::P256($body)
            }
            Curve::P384 => {
                use p384 as $c;
                $type::P384($body)
            }
            Curve::P521 => {
                use p521 as $c;
                $type::P521($body)
            }
        }
    };
}

impl Public {
    pub fn curve(&self) -> Curve {
        match self {
            Public::P256(_) => Curve::P256,
            Public::P384(_) => Curve::P384,
            Public::P521(_) => Curve::P521,
        }
    }

    pub fn from_spki(curve: Curve, der: &[u8]) -> Result<Public> {
        Ok(make!(Public, curve, |c| {
            c::PublicKey::from_public_key_der(der).map_err(|_| Error::Data)?
        }))
    }

    /// From the point, compressed or not.
    pub fn from_point(curve: Curve, point: &[u8]) -> Result<Public> {
        Ok(make!(Public, curve, |c| {
            c::PublicKey::from_sec1_bytes(point).map_err(|_| Error::Data)?
        }))
    }

    pub fn from_coordinates(curve: Curve, x: &[u8], y: &[u8]) -> Result<Public> {
        if x.len() != curve.size() || y.len() != curve.size() {
            return Err(Error::Data);
        }
        Public::from_point(curve, &[&[4], x, y].concat())
    }

    pub fn spki(&self) -> Result<Vec<u8>> {
        each!(Public, self, |c, k| {
            let _: &c::PublicKey = k;
            let der = k.to_public_key_der().map_err(|_| Error::Operation)?;
            Ok(der.into_vec())
        })
    }

    /// 4, x and y.
    pub fn point(&self) -> Vec<u8> {
        each!(Public, self, |c, k| {
            c::ecdsa::VerifyingKey::from(k)
                .to_sec1_point(false)
                .as_bytes()
                .to_vec()
        })
    }

    pub fn parts(&self) -> Parts {
        let point = self.point();
        let (x, y) = point[1..].split_at(self.curve().size());
        Parts {
            x: Some(x.to_vec()),
            y: Some(y.to_vec()),
            ..Parts::default()
        }
    }

    pub fn verify(&self, hash: &[u8], signature: &[u8]) -> bool {
        each!(Public, self, |c, k| {
            c::ecdsa::Signature::from_slice(signature).is_ok_and(|signature| {
                c::ecdsa::VerifyingKey::from(k)
                    .verify_prehash(hash, &signature)
                    .is_ok()
            })
        })
    }
}

impl Private {
    /// Draws until the number is a key: one below the order of the curve, and not 0.
    pub fn generate(curve: Curve) -> Result<Private> {
        for _ in 0..64 {
            let mut bytes = random::<66>()?;
            // 521 bits.
            bytes[0] &= 1;
            if let Ok(key) = Private::from_bytes(curve, &bytes[..curve.size()]) {
                return Ok(key);
            }
        }
        Err(Error::Operation)
    }

    fn from_bytes(curve: Curve, bytes: &[u8]) -> Result<Private> {
        if bytes.len() != curve.size() {
            return Err(Error::Data);
        }
        Ok(make!(Private, curve, |c| {
            c::SecretKey::from_slice(bytes).map_err(|_| Error::Data)?
        }))
    }

    pub fn from_scalar(d: &[u8], public: &Public) -> Result<Private> {
        let key = Private::from_bytes(public.curve(), d)?;
        if key.public().point() != public.point() {
            return Err(Error::Data);
        }
        Ok(key)
    }

    pub fn from_pkcs8(curve: Curve, der: &[u8]) -> Result<Private> {
        Ok(make!(Private, curve, |c| {
            c::SecretKey::from_pkcs8_der(der).map_err(|_| Error::Data)?
        }))
    }

    pub fn pkcs8(&self) -> Result<Zeroizing<Vec<u8>>> {
        each!(Private, self, |c, k| {
            let _: &c::SecretKey = k;
            let der = k.to_pkcs8_der().map_err(|_| Error::Operation)?;
            Ok(der.to_bytes())
        })
    }

    pub fn public(&self) -> Public {
        match self {
            Private::P256(k) => Public::P256(k.public_key()),
            Private::P384(k) => Public::P384(k.public_key()),
            Private::P521(k) => Public::P521(k.public_key()),
        }
    }

    pub fn parts(&self) -> Parts {
        Parts {
            d: Some(each!(Private, self, |c, k| {
                let _: &c::SecretKey = k;
                Zeroizing::new(k.to_bytes().to_vec())
            })),
            ..self.public().parts()
        }
    }

    pub fn sign(&self, hash: &[u8]) -> Result<Vec<u8>> {
        each!(Private, self, |c, k| {
            let signature: c::ecdsa::Signature = c::ecdsa::SigningKey::from(k)
                .sign_prehash_with_rng(&mut getrandom::SysRng, hash)
                .map_err(|_| Error::Operation)?;
            Ok(signature.to_bytes().to_vec())
        })
    }

    /// The x coordinate of the shared point.
    pub fn agree(&self, public: &Public) -> Result<Zeroizing<Vec<u8>>> {
        macro_rules! shared {
            ($k:expr, $p:expr) => {
                Zeroizing::new($k.diffie_hellman($p).raw_secret_bytes().to_vec())
            };
        }
        Ok(match (self, public) {
            (Private::P256(k), Public::P256(p)) => shared!(k, p),
            (Private::P384(k), Public::P384(p)) => shared!(k, p),
            (Private::P521(k), Public::P521(p)) => shared!(k, p),
            _ => return Err(Error::Operation),
        })
    }
}
