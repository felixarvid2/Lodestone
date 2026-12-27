//! The tokenizer's input stream (WHATWG HTML section 13.2.3): the text as UTF-8 with its
//! newlines normalised, what `document.write()` put in it, and the way back from a place in it
//! to the place in the source.
//!
//! One copy of the text is kept, a byte for each byte of UTF-8. What tells it from the source
//! is only kept where they differ: the line feeds that were a CR LF, and the parts scripts
//! wrote. Places in the text are byte indices on character boundaries.

/// A part of the text that `document.write()` put there, which has no place in the source.
#[derive(Debug)]
struct Written {
    start: usize,
    end: usize,
    /// How many written bytes there are before `start`.
    before: usize,
}

#[derive(Debug)]
pub(crate) struct Input {
    /// The input, CR LF and lone CR as LF: there is no CR in it.
    text: String,
    /// What follows, set aside while a script writes before it (see [`Input::hold`]): the end of
    /// the text first.
    after: Vec<String>,
    /// Where the LFs that were a CR LF are, counted without the written parts, in order.
    crlf: Vec<usize>,
    /// The written parts, in order, none touching another.
    written: Vec<Written>,
    /// [`Input::line_column`] counted lines up to this index, ending at `line` and `column`, so
    /// that positions asked for in input order cost linear time in all.
    counted: usize,
    line: u32,
    column: u32,
}

/// `text` with CR LF and lone CR as LF, and where in the result each LF that was a CR LF is.
fn normalize(text: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(text.len());
    let mut crlf = Vec::new();
    let mut rest = text;
    while let Some(cr) = rest.find('\r') {
        out.push_str(&rest[..cr]);
        rest = &rest[cr + 1..];
        if let Some(after) = rest.strip_prefix('\n') {
            crlf.push(out.len());
            rest = after;
        }
        out.push('\n');
    }
    out.push_str(rest);
    (out, crlf)
}

impl Input {
    pub(crate) fn new(source: &str) -> Self {
        let (text, crlf) = if source.contains('\r') {
            normalize(source)
        } else {
            (source.to_owned(), Vec::new())
        };
        Input {
            text,
            after: Vec::new(),
            crlf,
            written: Vec::new(),
            counted: 0,
            line: 1,
            column: 1,
        }
    }

    /// The whole text: what was read and what was not, but for what is set aside.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Sets aside the text from `at` on, so that what is put in at the end comes before it.
    pub(crate) fn hold(&mut self, at: usize) {
        self.after.push(self.text.split_off(at));
    }

    /// Puts back what [`Input::hold`] set aside last.
    pub(crate) fn go_on(&mut self) {
        self.text.push_str(&self.after.pop().unwrap_or_default());
    }

    /// Puts `text` in at `at`, as written by a script: its newlines are normalised on their
    /// own, and it takes no place in the source. Nothing before `at` moves.
    pub(crate) fn insert(&mut self, at: usize, text: &str) {
        if text.is_empty() {
            return;
        }
        let text = if text.contains('\r') {
            std::borrow::Cow::Owned(normalize(text).0)
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        let len = text.len();
        self.text.insert_str(at, &text);
        // The first written part that ends at `at` or after it: all before stay as they are.
        let i = self.written.partition_point(|w| w.end < at);
        match self.written.get_mut(i) {
            Some(w) if w.start <= at => w.end += len,
            next => {
                let before = match next {
                    Some(w) => w.before,
                    None => self
                        .written
                        .last()
                        .map_or(0, |w| w.before + w.end - w.start),
                };
                self.written.insert(
                    i,
                    Written {
                        start: at,
                        end: at + len,
                        before,
                    },
                );
            }
        }
        for w in &mut self.written[i + 1..] {
            w.start += len;
            w.end += len;
            w.before += len;
        }
    }

    /// The byte offset in the source of the character at `at` (its length for the end of the
    /// text). For written text, that of the source character it was put before.
    pub(crate) fn offset(&self, at: usize) -> usize {
        let i = self.written.partition_point(|w| w.start <= at);
        let written = match i.checked_sub(1).map(|i| &self.written[i]) {
            Some(w) => w.before + at.min(w.end) - w.start,
            None => 0,
        };
        let at = at - written;
        at + self.crlf.partition_point(|&lf| lf < at)
    }

    /// The 1-based line and column (in characters) in the source of the character at `at`.
    /// Saturates at `u32::MAX`.
    pub(crate) fn line_column(&mut self, at: usize) -> (u32, u32) {
        if at < self.counted {
            // Asked out of order (the tokenizer never moves back past a token): count again.
            self.counted = 0;
            self.line = 1;
            self.column = 1;
        }
        let mut from = self.counted;
        let first = self.written.partition_point(|w| w.end <= from);
        for w in self.written[first..].iter().take_while(|w| w.start < at) {
            // Text a script wrote has no place in the source: see `insert`.
            if from < w.start {
                count(&self.text[from..w.start], &mut self.line, &mut self.column);
            }
            from = w.end;
        }
        if from < at {
            count(&self.text[from..at], &mut self.line, &mut self.column);
        }
        self.counted = at;
        (self.line, self.column)
    }
}

/// Moves `line` and `column` past `text`.
fn count(text: &str, line: &mut u32, column: &mut u32) {
    let clamp = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let last = match text.rfind('\n') {
        Some(lf) => {
            let lines = text.as_bytes()[..=lf]
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
            *line = line.saturating_add(clamp(lines));
            *column = 1;
            &text[lf + 1..]
        }
        None => text,
    };
    *column = column.saturating_add(clamp(last.chars().count()));
}
