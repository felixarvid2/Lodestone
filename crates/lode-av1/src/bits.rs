//! The most-significant-bit-first reader of the OBU headers (specification section 4.10).

use crate::Error;

#[derive(Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Bits { data, pos: 0 }
    }

    /// Bytes consumed so far, a partly read byte counted.
    pub fn bytes_read(&self) -> usize {
        self.pos.div_ceil(8)
    }

    /// `f(n)` for `n <= 32`.
    pub fn f(&mut self, n: u32) -> Result<u32, Error> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *self.data.get(self.pos / 8).ok_or(Error::Truncated)?;
            v = (v << 1) | u32::from((byte >> (7 - self.pos % 8)) & 1);
            self.pos += 1;
        }
        Ok(v)
    }

    pub fn flag(&mut self) -> Result<bool, Error> {
        Ok(self.f(1)? != 0)
    }

    /// `su(n)`.
    pub fn su(&mut self, n: u32) -> Result<i32, Error> {
        let v = self.f(n)? as i32;
        let sign = 1i32 << (n - 1);
        Ok(if v & sign != 0 { v - 2 * sign } else { v })
    }

    /// `ns(n)`.
    pub fn ns(&mut self, n: u32) -> Result<u32, Error> {
        let w = 32 - n.leading_zeros();
        let m = (1u32 << w) - n;
        let v = self.f(w - 1)?;
        if v < m {
            return Ok(v);
        }
        Ok((v << 1) - m + self.f(1)?)
    }

    pub fn uvlc(&mut self) -> Result<u32, Error> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros >= 32 {
                return Ok(u32::MAX);
            }
        }
        Ok(self.f(zeros)? + ((1u32 << zeros) - 1))
    }
}

/// `leb128()` from the start of `data`: the value and its length in bytes.
pub(crate) fn leb128(data: &[u8]) -> Result<(u64, usize), Error> {
    let mut v = 0u64;
    for i in 0..8 {
        let b = *data.get(i).ok_or(Error::Truncated)?;
        v |= u64::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Ok((v, i + 1));
        }
    }
    Err(Error::Invalid("leb128"))
}
