//! IndexedDB keys as bytes whose lexicographic order is key order: number < date < string <
//! binary < array. No encoding is a prefix of another, so the bytes of `key` followed by 0 sort
//! after `key` and before every greater key.

/// A validated key (see `key` in `indexed.js`).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::dom) enum Key {
    Number(f64),
    Date(f64),
    Text(Vec<u16>),
    Binary(Vec<u8>),
    Array(Vec<Key>),
}

pub(super) type Bytes = Box<[u8]>;

const NUMBER: u8 = 0x10;
const DATE: u8 = 0x20;
const TEXT: u8 = 0x30;
const BINARY: u8 = 0x40;
const ARRAY: u8 = 0x50;
/// Ends a string, a binary key and an array; lower than every tag and unit, so shorter is first.
const END: u8 = 0;
const SIGN: u64 = 1 << 63;

impl Key {
    pub(super) fn encode(&self) -> Bytes {
        let mut out = Vec::new();
        self.write(&mut out);
        out.into()
    }

    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Number(n) => number(out, NUMBER, *n),
            Self::Date(n) => number(out, DATE, *n),
            Self::Text(s) => {
                out.push(TEXT);
                s.iter().for_each(|&u| unit(out, u));
                out.push(END);
            }
            Self::Binary(b) => {
                out.push(BINARY);
                b.iter().for_each(|&u| unit(out, u.into()));
                out.push(END);
            }
            Self::Array(a) => {
                out.push(ARRAY);
                a.iter().for_each(|k| k.write(out));
                out.push(END);
            }
        }
    }

    /// The key that `bytes` encodes. -0 reads back as 0.
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        Self::read(&mut bytes.iter().copied())
    }

    fn read(bytes: &mut impl Iterator<Item = u8>) -> Option<Self> {
        let tag = bytes.next()?;
        Self::tagged(tag, bytes)
    }

    fn tagged(tag: u8, bytes: &mut impl Iterator<Item = u8>) -> Option<Self> {
        Some(match tag {
            NUMBER | DATE => {
                let mut raw = 0;
                for _ in 0..8 {
                    raw = raw << 8 | u64::from(bytes.next()?);
                }
                let n = f64::from_bits(if raw & SIGN == 0 { !raw } else { raw ^ SIGN });
                if tag == NUMBER {
                    Self::Number(n)
                } else {
                    Self::Date(n)
                }
            }
            TEXT => Self::Text(units(bytes)?),
            BINARY => Self::Binary(units(bytes)?.into_iter().map(|u| u as u8).collect()),
            ARRAY => {
                let mut items = Vec::new();
                loop {
                    match bytes.next()? {
                        END => break Self::Array(items),
                        tag => items.push(Self::tagged(tag, bytes)?),
                    }
                }
            }
            _ => return None,
        })
    }
}

/// The smallest byte string after `key` and everything that starts with it.
pub(super) fn after(key: &[u8]) -> Bytes {
    let mut out = key.to_vec();
    out.push(0);
    out.into()
}

fn number(out: &mut Vec<u8>, tag: u8, n: f64) {
    // -0 and 0 are one key.
    let raw = if n == 0.0 { 0.0 } else { n }.to_bits();
    let raw = if raw & SIGN == 0 { raw | SIGN } else { !raw };
    out.push(tag);
    out.extend_from_slice(&raw.to_be_bytes());
}

/// One UTF-16 unit plus 1 in one to three bytes, ordered as the units are.
fn unit(out: &mut Vec<u8>, u: u16) {
    let v = u32::from(u) + 1;
    match v {
        ..0x80 => out.push(v as u8),
        0x80..0x4000 => out.extend_from_slice(&[0x80 | (v >> 8) as u8, v as u8]),
        _ => out.extend_from_slice(&[0xc0 | (v >> 16) as u8, (v >> 8) as u8, v as u8]),
    }
}

fn units(bytes: &mut impl Iterator<Item = u8>) -> Option<Vec<u16>> {
    let mut out = Vec::new();
    loop {
        let lead = bytes.next()?;
        let v = match lead {
            END => return Some(out),
            1..0x80 => u32::from(lead),
            0x80..0xc0 => u32::from(lead & 0x3f) << 8 | u32::from(bytes.next()?),
            _ => {
                let high = u32::from(lead & 0x3f) << 16 | u32::from(bytes.next()?) << 8;
                high | u32::from(bytes.next()?)
            }
        };
        out.push((v - 1) as u16);
    }
}

#[cfg(test)]
mod tests {
    use super::Key;

    #[test]
    fn encoded_keys_keep_their_order_and_read_back() {
        use Key::{Array, Binary, Date, Number, Text};
        let units = [0, 1, 0x7e, 0x7f, 0x80, 0x3ffe, 0x3fff, 0xd800, 0xffff];
        let mut keys: Vec<Key> = [f64::NEG_INFINITY, -1e300, -1.5, -5e-324, 0.0, 5e-324, 1.0]
            .into_iter()
            .chain([2.0, 1e300, f64::INFINITY])
            .map(Number)
            .collect();
        keys.extend([Date(-1.0), Date(0.0), Date(1.0), Text(vec![])]);
        for u in units {
            keys.extend([Text(vec![u]), Text(vec![u, 0])]);
        }
        keys.push(Binary(vec![]));
        for b in [0, 1, 0x7f, 0x80, 0xff] {
            keys.extend([Binary(vec![b]), Binary(vec![b, 0])]);
        }
        keys.extend([
            Array(vec![]),
            Array(vec![Number(1.0)]),
            Array(vec![Number(1.0), Number(0.0)]),
            Array(vec![Number(2.0)]),
            Array(vec![Text(vec![])]),
            Array(vec![Array(vec![])]),
            Array(vec![Array(vec![]), Number(1.0)]),
        ]);
        // Text(u), Text(u, 0) pairs were pushed in unit order, the others by hand.
        for pair in keys.windows(2) {
            assert!(pair[0].encode() < pair[1].encode(), "{pair:?}");
        }
        for key in &keys {
            assert_eq!(Key::decode(&key.encode()).as_ref(), Some(key));
        }
        assert_eq!(Number(-0.0).encode(), Number(0.0).encode());
    }
}
