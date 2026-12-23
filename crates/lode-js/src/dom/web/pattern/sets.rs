//! Translate finite ASCII class intersections and differences to a flat
//! regex-lite class. Never evaluate an input pattern in the page's JS VM.
use std::{borrow::Cow, fmt::Write};

struct Parser<'a> {
    input: &'a [u8],
    ignore_case: bool,
}

impl Parser<'_> {
    fn eat(&mut self, token: &[u8]) -> bool {
        if let Some(rest) = self.input.strip_prefix(token) {
            self.input = rest;
            return true;
        }
        false
    }

    fn next(&mut self) -> Option<u8> {
        let (&first, rest) = self.input.split_first()?;
        self.input = rest;
        first.is_ascii().then_some(first)
    }

    fn char(&mut self) -> Option<u8> {
        match self.next()? {
            b'\\' => match self.next()? {
                b'x' => {
                    let hi = (self.next()? as char).to_digit(16)?;
                    let lo = (self.next()? as char).to_digit(16)?;
                    (hi < 8).then_some((hi * 16 + lo) as u8)
                }
                b'n' => Some(b'\n'),
                b'r' => Some(b'\r'),
                b't' => Some(b'\t'),
                b if b.is_ascii_punctuation() => Some(b),
                _ => None,
            },
            b'[' | b']' | b'-' => None,
            c => Some(c),
        }
    }

    fn range(&self, start: u8, end: u8) -> u128 {
        let mut set = 0;
        for b in start..=end {
            set |= 1u128 << b;
            if self.ignore_case {
                set |= (1u128 << b.to_ascii_lowercase()) | (1u128 << b.to_ascii_uppercase());
            }
        }
        set
    }

    fn operand(&mut self, depth: usize, allow_range: bool) -> Option<u128> {
        if self.eat(b"[") {
            return self.class(depth + 1);
        }
        if self.eat(br"\d") {
            return Some(self.range(b'0', b'9'));
        }
        if self.eat(br"\w") {
            return Some(
                self.range(b'0', b'9')
                    | self.range(b'a', b'z')
                    | self.range(b'A', b'Z')
                    | (1u128 << b'_'),
            );
        }
        let start = self.char()?;
        let end = if !self.input.starts_with(b"--") && self.eat(b"-") {
            if !allow_range {
                return None;
            }
            let end = self.char()?;
            if self.input.starts_with(b"--") || self.input.starts_with(b"&&") {
                return None;
            }
            end
        } else {
            start
        };
        (start <= end).then(|| self.range(start, end))
    }

    fn class(&mut self, depth: usize) -> Option<u128> {
        // A complement includes non-ASCII scalars and cannot be represented
        // by this finite set. Do not silently truncate it.
        if depth > 24 || self.input.starts_with(b"^") {
            return None;
        }
        let mut set = self.operand(depth, true)?;
        let mut operator = None;
        while !self.eat(b"]") {
            let op = if self.eat(b"&&") {
                b'&'
            } else if self.eat(b"--") {
                b'-'
            } else {
                b'+'
            };
            if operator.replace(op).is_some_and(|prev| prev != op) {
                return None;
            }
            let rhs = self.operand(depth, op == b'+')?;
            match op {
                b'&' => set &= rhs,
                b'-' => set &= !rhs,
                _ => set |= rhs,
            }
        }
        Some(set)
    }
}

fn emit(out: &mut String, set: u128) -> Option<()> {
    if set == 0 {
        out.push_str(r"[^\x00-\x{10FFFF}]");
        return Some(());
    }
    out.push('[');
    let mut at = 0;
    while at < 128 {
        if set & (1 << at) == 0 {
            at += 1;
            continue;
        }
        let start = at;
        while at < 127 && set & (1 << (at + 1)) != 0 {
            at += 1
        }
        write!(out, r"\x{start:02X}").ok()?;
        if at > start {
            write!(out, r"-\x{at:02X}").ok()?
        }
        at += 1;
    }
    out.push(']');
    Some(())
}

pub(super) fn expand(source: &str, ignore_case: bool) -> Option<Cow<'_, str>> {
    if !source.contains("&&") && !source.contains("--") {
        return Some(Cow::Borrowed(source));
    }
    let mut out = String::new();
    let mut chars = source.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        if ch == '\\' {
            out.push(ch);
            out.push(chars.next()?.1);
            continue;
        }
        if ch != '[' {
            out.push(ch);
            continue;
        }
        let mut nested = 1;
        let mut compound = false;
        while nested != 0 {
            match chars.next()?.1 {
                '\\' => {
                    chars.next()?;
                }
                '[' => nested += 1,
                ']' => nested -= 1,
                c @ ('&' | '-') if chars.peek().is_some_and(|v| v.1 == c) => compound = true,
                _ => {}
            }
        }
        let end = chars.peek().map_or(source.len(), |v| v.0);
        if compound {
            let mut parser = Parser {
                input: &source.as_bytes()[at + 1..end],
                ignore_case,
            };
            // The operands were folded before subtraction/intersection.
            // Keep the emitted hexadecimal range endpoints single-valued.
            if ignore_case {
                out.push_str("(?-i:");
            }
            emit(&mut out, parser.class(1)?)?;
            if ignore_case {
                out.push(')');
            }
            if !parser.input.is_empty() || out.len() > 8192 {
                return None;
            }
        } else {
            out.push_str(&source[at..end]);
        }
    }
    (out.encode_utf16().count() <= 8192).then_some(Cow::Owned(out))
}
