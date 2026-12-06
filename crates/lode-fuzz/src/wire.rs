//! A tiny byte format for the structured network targets: a length-prefixed string and byte
//! reader that never fails (a short input reads as zeros and empty strings), and the matching
//! writer the generators use. Any byte string is a valid input, so libFuzzer and the byte
//! mutator work on it too.
//!
//! A length is one byte, or `255` followed by a little-endian `u16` that is added to 255 (so
//! up to 65790 bytes, enough for a hostile `Location`).

#[derive(Debug)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, pos: 0 }
    }

    pub fn u8(&mut self) -> u8 {
        let b = self.data.get(self.pos).copied().unwrap_or(0);
        self.pos = (self.pos + 1).min(self.data.len());
        b
    }

    /// A value in `0..n` (`n == 0` gives 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            usize::from(self.u8()) % n
        }
    }

    fn len(&mut self) -> usize {
        let b = usize::from(self.u8());
        if b < 255 {
            b
        } else {
            255 + usize::from(self.u8()) + (usize::from(self.u8()) << 8)
        }
    }

    pub fn bytes(&mut self) -> &'a [u8] {
        let n = self.len().min(self.data.len() - self.pos);
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        out
    }

    /// A string; invalid UTF-8 becomes U+FFFD.
    pub fn string(&mut self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }

    /// Everything not read yet.
    pub fn rest(&mut self) -> &'a [u8] {
        let out = &self.data[self.pos..];
        self.pos = self.data.len();
        out
    }
}

#[derive(Debug, Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u8(&mut self, b: u8) -> &mut Writer {
        self.0.push(b);
        self
    }

    pub fn bytes(&mut self, b: &[u8]) -> &mut Writer {
        let n = b.len().min(255 + 65535);
        if n < 255 {
            self.0.push(n as u8);
        } else {
            let extra = n - 255;
            self.0.extend([255, extra as u8, (extra >> 8) as u8]);
        }
        self.0.extend_from_slice(&b[..n]);
        self
    }

    pub fn string(&mut self, s: &str) -> &mut Writer {
        self.bytes(s.as_bytes())
    }

    pub fn raw(&mut self, b: &[u8]) -> &mut Writer {
        self.0.extend_from_slice(b);
        self
    }
}
