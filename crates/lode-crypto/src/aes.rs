//! AES with keys of 128, 192 and 256 bits: CBC, CTR, GCM and key wrap (RFC 3394).
use crate::{Error, Result};
use aes::{
    Aes128, Aes192, Aes256, Block,
    cipher::{
        BlockCipherEncrypt, BlockModeDecrypt, BlockModeEncrypt, KeyInit, KeyIvInit,
        block_padding::Pkcs7,
    },
};
use aes_kw::AesKw;
use ghash::{GHash, universal_hash::UniversalHash};
use ring::aead;
use subtle::ConstantTimeEq;

/// How the blocks are put together, with what that needs besides the key.
#[derive(Clone, Copy, Debug)]
pub enum Mode<'a> {
    /// With PKCS #7 padding.
    Cbc { iv: &'a [u8] },
    /// The last `length` bits of the block count, the ones before stay.
    Ctr { counter: &'a [u8], length: u32 },
    /// `tag` is the length of the tag in bits.
    Gcm {
        iv: &'a [u8],
        data: &'a [u8],
        tag: u32,
    },
}

/// Runs `$body` with `$c` as the cipher for a key of this length.
macro_rules! with {
    ($key:expr, $c:ident => $body:expr) => {
        match $key.len() {
            16 => {
                type $c = Aes128;
                $body
            }
            24 => {
                type $c = Aes192;
                $body
            }
            32 => {
                type $c = Aes256;
                $body
            }
            _ => Err(Error::Operation),
        }
    };
}

impl Mode<'_> {
    pub fn encrypt(self, key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
        match self {
            Mode::Cbc { iv } => with!(key, C => {
                let cbc = cbc::Encryptor::<C>::new_from_slices(key, iv).map_err(|_| Error::Operation)?;
                Ok(cbc.encrypt_padded_vec::<Pkcs7>(data))
            }),
            Mode::Ctr { counter, length } => ctr(key, counter, length, data),
            Mode::Gcm { iv, data: aad, tag } => {
                check(tag)?;
                if let Some((key, iv)) = whole(key, iv, tag) {
                    let mut out = Vec::with_capacity(data.len() + 16);
                    out.extend(data);
                    key.seal_in_place_append_tag(iv, aead::Aad::from(aad), &mut out)
                        .map_err(|_| Error::Operation)?;
                    return Ok(out);
                }
                with!(key, C => {
                    let gcm = Gcm::<C>::new(key, iv)?;
                    let mut out = data.to_vec();
                    gcm.stream(&mut out);
                    let full = gcm.tag(aad, &out);
                    out.extend(&full[..tag as usize / 8]);
                    Ok(out)
                })
            }
        }
    }

    pub fn decrypt(self, key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
        match self {
            Mode::Cbc { iv } => with!(key, C => {
                let cbc = cbc::Decryptor::<C>::new_from_slices(key, iv).map_err(|_| Error::Operation)?;
                cbc.decrypt_padded_vec::<Pkcs7>(data).map_err(|_| Error::Operation)
            }),
            Mode::Ctr { counter, length } => ctr(key, counter, length, data),
            Mode::Gcm { iv, data: aad, tag } => {
                check(tag)?;
                if let Some((key, iv)) = whole(key, iv, tag) {
                    let mut out = data.to_vec();
                    let length = key
                        .open_in_place(iv, aead::Aad::from(aad), &mut out)
                        .map_err(|_| Error::Operation)?
                        .len();
                    out.truncate(length);
                    return Ok(out);
                }
                let length = data.len().checked_sub(tag as usize / 8);
                let (data, given) = data.split_at(length.ok_or(Error::Operation)?);
                with!(key, C => {
                    let gcm = Gcm::<C>::new(key, iv)?;
                    let full = gcm.tag(aad, data);
                    if !bool::from(full[..given.len()].ct_eq(given)) {
                        return Err(Error::Operation);
                    }
                    let mut out = data.to_vec();
                    gcm.stream(&mut out);
                    Ok(out)
                })
            }
        }
    }
}

fn check(tag: u32) -> Result<()> {
    if matches!(tag, 32 | 64 | 96 | 104 | 112 | 120 | 128) {
        Ok(())
    } else {
        Err(Error::Operation)
    }
}

/// What `ring` takes, which is what nearly every page uses.
fn whole(key: &[u8], iv: &[u8], tag: u32) -> Option<(aead::LessSafeKey, aead::Nonce)> {
    let algorithm = match key.len() {
        16 => &aead::AES_128_GCM,
        32 => &aead::AES_256_GCM,
        _ => return None,
    };
    if tag != 128 {
        return None;
    }
    let iv = aead::Nonce::try_assume_unique_for_key(iv).ok()?;
    let key = aead::UnboundKey::new(algorithm, key).ok()?;
    Some((aead::LessSafeKey::new(key), iv))
}

/// Adds the key stream that starts at `start` and counts in its last `bits` bits.
fn stream(
    cipher: &impl BlockCipherEncrypt<BlockSize = aes::cipher::consts::U16>,
    start: u128,
    bits: u32,
    data: &mut [u8],
) {
    let mask = u128::MAX >> (128 - bits);
    let mut count = start & mask;
    for data in data.chunks_mut(16 * 32) {
        let mut blocks = [Block::default(); 32];
        let blocks = &mut blocks[..data.len().div_ceil(16)];
        for block in blocks.iter_mut() {
            *block = (start & !mask | count).to_be_bytes().into();
            count = count.wrapping_add(1) & mask;
        }
        cipher.encrypt_blocks(blocks);
        for (byte, key) in data.iter_mut().zip(blocks.iter().flatten()) {
            *byte ^= key;
        }
    }
}

fn ctr(key: &[u8], counter: &[u8], length: u32, data: &[u8]) -> Result<Vec<u8>> {
    let counter: [u8; 16] = counter.try_into().map_err(|_| Error::Operation)?;
    if !(1..=128).contains(&length) {
        return Err(Error::Operation);
    }
    // More blocks than there are counts would use a part of the key stream twice.
    let blocks = data.len().div_ceil(16) as u128;
    if length < 128 && blocks > 1 << length {
        return Err(Error::Operation);
    }
    with!(key, C => {
        let cipher = C::new_from_slice(key).map_err(|_| Error::Operation)?;
        let mut out = data.to_vec();
        stream(&cipher, u128::from_be_bytes(counter), length, &mut out);
        Ok(out)
    })
}

/// GCM as in NIST SP 800-38D, for the key, IV and tag lengths that `ring` does not have.
struct Gcm<C> {
    cipher: C,
    hash: GHash,
    /// The block before the first of the key stream.
    first: u128,
}
impl<C: KeyInit + BlockCipherEncrypt<BlockSize = aes::cipher::consts::U16>> Gcm<C> {
    fn new(key: &[u8], iv: &[u8]) -> Result<Gcm<C>> {
        if iv.is_empty() {
            return Err(Error::Operation);
        }
        let cipher = C::new_from_slice(key).map_err(|_| Error::Operation)?;
        let mut subkey = Block::default();
        cipher.encrypt_block(&mut subkey);
        let hash = GHash::new(&subkey);
        let mut block = [0; 16];
        if iv.len() == 12 {
            block[..12].copy_from_slice(iv);
            block[15] = 1;
        } else {
            block = digest(&hash, &[], iv, 0, iv.len());
        }
        Ok(Gcm {
            cipher,
            hash,
            first: u128::from_be_bytes(block),
        })
    }

    fn stream(&self, data: &mut [u8]) {
        let low = (self.first as u32).wrapping_add(1);
        let start = self.first >> 32 << 32 | u128::from(low);
        stream(&self.cipher, start, 32, data);
    }

    fn tag(&self, aad: &[u8], data: &[u8]) -> [u8; 16] {
        let hash = digest(&self.hash, aad, data, aad.len(), data.len());
        let mut block: Block = self.first.to_be_bytes().into();
        self.cipher.encrypt_block(&mut block);
        std::array::from_fn(|i| hash[i] ^ block[i])
    }
}

/// GHASH of `a` and `b`, each filled with zeros to whole blocks, and the two lengths.
fn digest(hash: &GHash, a: &[u8], b: &[u8], first: usize, second: usize) -> [u8; 16] {
    let mut hash = hash.clone();
    hash.update_padded(a);
    hash.update_padded(b);
    let lengths = ((first as u128 * 8) << 64) | (second as u128 * 8);
    hash.update(&[lengths.to_be_bytes().into()]);
    hash.finalize().into()
}

/// Wraps a key with another. `data` is at least two blocks of eight bytes.
pub fn wrap(key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 16 || !data.len().is_multiple_of(8) {
        return Err(Error::Operation);
    }
    with!(key, C => {
        let cipher = AesKw::<C>::new_from_slice(key).map_err(|_| Error::Operation)?;
        let mut out = vec![0; data.len() + 8];
        cipher.wrap_key(data, &mut out).map_err(|_| Error::Operation)?;
        Ok(out)
    })
}

pub fn unwrap(key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 24 || !data.len().is_multiple_of(8) {
        return Err(Error::Operation);
    }
    with!(key, C => {
        let cipher = AesKw::<C>::new_from_slice(key).map_err(|_| Error::Operation)?;
        let mut out = vec![0; data.len() - 8];
        cipher.unwrap_key(data, &mut out).map_err(|_| Error::Operation)?;
        Ok(out)
    })
}
