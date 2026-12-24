//! The symbol decoder (specification section 8.2): a binary-search-free arithmetic decoder over
//! adaptive cumulative distributions.
//!
//! A CDF of `N` symbols is an array of `N + 1` values: `32768 - cdf[i]` of the specification for
//! `i < N` (so `a[N - 1]` is 0) and the adaptation counter in `a[N]`. `value` holds the 15 bits
//! of `SymbolValue` at its top and the bits not used yet below them; data past the end reads as
//! the specification's zero padding.

#[derive(Debug)]
pub(crate) struct Msac<'a> {
    data: &'a [u8],
    pos: usize,
    value: u64,
    /// Bits below the 15 of `SymbolValue`.
    count: u32,
    range: u32,
    update: bool,
}

impl<'a> Msac<'a> {
    pub fn new(data: &'a [u8], disable_cdf_update: bool) -> Self {
        // The first 15 bits, inverted, are the value; the leading bit of the window is 0.
        let mut m = Msac {
            data,
            pos: 0,
            value: 0,
            count: 0,
            range: 1 << 15,
            update: !disable_cdf_update,
        };
        for _ in 0..7 {
            m.value = (m.value << 8) | u64::from(!m.next_byte());
        }
        m.count = 56 - 15;
        m
    }

    #[inline]
    fn next_byte(&mut self) -> u8 {
        let b = self.data.get(self.pos).copied().unwrap_or(0);
        self.pos += 1;
        b
    }

    /// Whether much more was read than the data holds: the tile was cut short.
    pub fn overrun(&self) -> bool {
        self.pos > self.data.len() + 16
    }

    #[inline]
    fn refill(&mut self) {
        if self.count < 16 {
            // At most 63 bits are in use: 15 of the value and up to 48 below.
            let rest = self.data.get(self.pos..self.pos + 4);
            if let Some(&[a, b, c, d]) = rest {
                self.value = (self.value << 32) | u64::from(!u32::from_be_bytes([a, b, c, d]));
                self.pos += 4;
                self.count += 32;
            } else {
                while self.count < 41 {
                    let b = self.next_byte();
                    self.value = (self.value << 8) | u64::from(!b);
                    self.count += 8;
                }
            }
        }
    }

    #[inline]
    fn normalize(&mut self, range: u32) {
        let bits = range.leading_zeros() - 16;
        self.range = range << bits;
        self.count -= bits;
        self.refill();
    }

    /// `read_symbol`.
    #[inline]
    pub fn symbol<const M: usize>(&mut self, cdf: &mut [u16; M]) -> usize {
        let n = M - 1;
        let value = (self.value >> self.count) as u32;
        let r = self.range >> 8;
        let mut prev = self.range;
        let mut s = 0;
        let mut cur = ((r * u32::from(cdf[0] >> 6)) >> 1) + 4 * (n as u32 - 1);
        while value < cur && s < n - 1 {
            s += 1;
            prev = cur;
            cur = ((r * u32::from(cdf[s] >> 6)) >> 1) + 4 * (n - s - 1) as u32;
        }
        self.value = self.value.wrapping_sub(u64::from(cur) << self.count);
        self.normalize((prev.wrapping_sub(cur)).max(1));
        if self.update {
            let count = cdf[n];
            let rate = 3
                + u16::from(count > 15)
                + u16::from(count > 31)
                + (usize::BITS - 1 - n.leading_zeros()).min(2) as u16;
            for (i, v) in cdf[..n - 1].iter_mut().enumerate() {
                if i < s {
                    *v += (32768 - *v) >> rate;
                } else {
                    *v -= *v >> rate;
                }
            }
            cdf[n] = count + u16::from(count < 32);
        }
        s
    }

    /// A two-symbol `read_symbol`.
    #[inline]
    pub fn flag(&mut self, cdf: &mut [u16; 3]) -> bool {
        self.symbol(cdf) != 0
    }

    /// `read_symbol` of a CDF that is derived on the spot and then thrown away:
    /// `prob` is `32768 - cdf[0]` of the two-symbol array.
    pub fn flag_static(&mut self, prob: u16) -> bool {
        let value = (self.value >> self.count) as u32;
        let cur = (((self.range >> 8) * u32::from(prob >> 6)) >> 1) + 4;
        let bit = value < cur;
        let range = if bit {
            cur
        } else {
            self.value = self.value.wrapping_sub(u64::from(cur) << self.count);
            self.range.wrapping_sub(cur)
        };
        self.normalize(range.max(1));
        bit
    }

    /// `read_bool`: an even chance.
    #[inline]
    pub fn bool(&mut self) -> bool {
        self.flag_static(1 << 14)
    }

    /// `read_literal`.
    pub fn literal(&mut self, n: u32) -> u32 {
        let mut x = 0;
        for _ in 0..n {
            x = (x << 1) | u32::from(self.bool());
        }
        x
    }

    /// `NS(n)` of an arithmetic-coded literal.
    pub fn ns(&mut self, n: u32) -> u32 {
        let w = 32 - n.leading_zeros();
        let m = (1u32 << w) - n;
        let v = self.literal(w - 1);
        if v < m {
            v
        } else {
            (v << 1) - m + self.literal(1)
        }
    }
}
