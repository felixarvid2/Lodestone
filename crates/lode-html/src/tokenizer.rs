//! The HTML tokenizer (WHATWG HTML section 13.2.5) as a pull-based state machine.
//!
//! Differences from the spec, all deliberate simplifications:
//! * The script data end tag open/name states are folded into one lookahead
//!   ([`Tokenizer::raw_less_than`]); the observable tokens are the same.
//! * The comment `<!--` nesting states only affect parse errors and are omitted.
//! * `<![CDATA[` is a CDATA section when the adjusted current node is not an
//!   HTML element (the tree builder tells the tokenizer with
//!   [`Tokenizer::set_foreign`]); otherwise it is a bogus comment.
//! * Character tokens are coalesced into one [`Token::Character`] per run.
//! * Processing instructions (`<?target data?>`, section 13.2.5.72) are tokenized
//!   as the current spec does, except that the parser sanitizer configuration
//!   is null, so no target is dropped.

use crate::ParseError;
use crate::entities;
use crate::input::Input;
use std::borrow::Cow;
use std::collections::VecDeque;

/// A token produced by the [`Tokenizer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Doctype {
        name: Option<String>,
        public_id: Option<String>,
        system_id: Option<String>,
        force_quirks: bool,
    },
    StartTag {
        name: String,
        /// Attributes in source order, duplicates already dropped (first wins).
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    EndTag {
        name: String,
    },
    Comment(String),
    /// A processing instruction (`<?target data?>`). `target` keeps its case;
    /// `data` is the text between the target and the closing `?>` (`>` also
    /// closes it), with `??` collapsed to `?` as the spec requires.
    ProcessingInstruction {
        target: String,
        data: String,
    },
    /// A run of text (character references already decoded).
    Character(String),
    /// A U+0000 NULL character token. In HTML content it is ignored; in
    /// foreign content it is inserted as U+FFFD without setting the
    /// frameset-ok flag (section 13.2.6.5).
    Null,
    Eof,
}

/// States the tree builder may switch the tokenizer into.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TextState {
    Data,
    /// `title`, `textarea`
    Rcdata,
    /// `style`, `xmp`, `iframe`, `noembed`, `noframes`, `noscript`
    Rawtext,
    Script,
    Plaintext,
}

/// The states up to `Plaintext` hold nothing but text (and `Tokenizer::temp`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum St {
    Data,
    Rcdata,
    Rawtext,
    Script,
    ScriptEscapeStart,
    ScriptEscapeStartDash,
    ScriptEscaped,
    ScriptEscapedDash,
    ScriptEscapedDashDash,
    ScriptDoubleEscapeStart,
    ScriptDoubleEscaped,
    ScriptDoubleEscapedDash,
    ScriptDoubleEscapedDashDash,
    ScriptDoubleEscapeEnd,
    Plaintext,
    TagOpen,
    EndTagOpen,
    TagName,
    BeforeAttrName,
    AttrName,
    AfterAttrName,
    BeforeAttrValue,
    AttrValueDq,
    AttrValueSq,
    AttrValueUnq,
    AfterAttrValueQuoted,
    SelfClosing,
    PiOpen,
    PiTarget,
    AfterPiTarget,
    PiData,
    PiQuestionable,
    CdataSection,
    CdataSectionBracket,
    CdataSectionEnd,
    BogusComment,
    MarkupDeclOpen,
    CommentStart,
    CommentStartDash,
    Comment,
    CommentEndDash,
    CommentEnd,
    CommentEndBang,
    Doctype,
    BeforeDoctypeName,
    DoctypeName,
    AfterDoctypeName,
    AfterDoctypePublicKw,
    BeforeDoctypePublicId,
    PublicIdDq,
    PublicIdSq,
    AfterDoctypePublicId,
    BetweenPubSys,
    AfterDoctypeSystemKw,
    BeforeDoctypeSystemId,
    SystemIdDq,
    SystemIdSq,
    AfterDoctypeSystemId,
    BogusDoctype,
}

#[derive(Default)]
struct TagBuilder {
    name: String,
    attrs: Vec<(String, String)>,
    /// Where the values of the kept `on*` attributes start (see
    /// [`Tokenizer::record_attribute_starts`]): attribute name, line, column.
    starts: Vec<AttributeStart>,
    is_end: bool,
    self_closing: bool,
}

/// Where the value of a start tag's attribute starts in the input: the attribute's name and the
/// 1-based line and column (in characters) of the value's first character, as
/// [`Tokenizer::position`] counts them.
pub type AttributeStart = (String, u32, u32);

#[derive(Default)]
struct DoctypeBuilder {
    name: Option<String>,
    public_id: Option<String>,
    system_id: Option<String>,
    force_quirks: bool,
}

/// Maximum attributes kept per tag (the DOM de-duplicates quadratically).
pub(crate) const MAX_ATTRS: usize = 512;
const MAX_ERRORS: usize = 1000;

fn is_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0c' | ' ')
}

/// Pull-based HTML tokenizer. Iterating yields tokens up to (not including) EOF.
#[derive(Debug)]
pub struct Tokenizer {
    input: Input,
    /// The byte in `input` where the next unread character starts.
    pos: usize,
    state: St,
    queue: VecDeque<Token>,
    text: String,
    finished: bool,
    last_start_tag: String,
    tag: TagBuilder,
    attr_name: String,
    attr_value: String,
    attr_active: bool,
    /// Where the value of the attribute being read starts, when it is recorded.
    attr_value_start: Option<(u32, u32)>,
    /// Whether value starts of `on*` attributes are recorded.
    record_starts: bool,
    /// The recorded value starts of each start tag emitted, oldest first (one entry per start
    /// tag while recording).
    tag_starts: VecDeque<Vec<AttributeStart>>,
    comment: String,
    /// The "temporary buffer" of the script double-escape states.
    temp: String,
    /// The processing instruction being tokenized: target and data.
    pi_target: String,
    pi_data: String,
    doctype: DoctypeBuilder,
    /// Whether the adjusted current node is not an HTML element, so that
    /// `<![CDATA[` starts a CDATA section rather than a bogus comment.
    foreign: bool,
    errors: Vec<ParseError>,
}

impl std::fmt::Debug for TagBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TagBuilder")
            .field("name", &self.name)
            .finish()
    }
}

impl std::fmt::Debug for DoctypeBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DoctypeBuilder")
            .field("name", &self.name)
            .finish()
    }
}

const ONES: u64 = u64::from_ne_bytes([1; 8]);
const HIGHS: u64 = u64::from_ne_bytes([0x80; 8]);

/// How many bytes of `bytes` come before the first that is one of `stops` (all ASCII, so that
/// is a character boundary), looking at eight at a time.
fn run_to<const N: usize>(bytes: &[u8], stops: [u8; N]) -> usize {
    let mut words = bytes.chunks_exact(8);
    let mut run = 0;
    for word in &mut words {
        let mut w = [0; 8];
        w.copy_from_slice(word);
        let w = u64::from_le_bytes(w);
        // The high bit of each byte of `w` that is a stop. Bytes above the lowest stop may be
        // marked wrongly, which does not matter: only the lowest is looked at.
        let mut found = 0;
        for stop in stops {
            let x = w ^ (ONES * u64::from(stop));
            found |= x.wrapping_sub(ONES) & !x & HIGHS;
        }
        if found != 0 {
            return run + (found.trailing_zeros() / 8) as usize;
        }
        run += 8;
    }
    let rest = words.remainder();
    run + rest
        .iter()
        .position(|b| stops.contains(b))
        .unwrap_or(rest.len())
}

/// How many bytes of `bytes` come before the first that `stop` picks, for names and other
/// short runs. `stop` picks only ASCII.
fn short_run(bytes: &[u8], stop: impl Fn(u8) -> bool) -> usize {
    bytes.iter().position(|&b| stop(b)).unwrap_or(bytes.len())
}

/// Whether `b` ends a tag name (and, with `=`, an attribute name).
fn ends_name(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | b'\x0c' | b' ' | b'/' | b'>' | b'\0')
}

impl Tokenizer {
    /// Preprocesses `input` (CR LF and lone CR become LF) and starts in the data state.
    pub fn new(input: &str) -> Self {
        Tokenizer {
            input: Input::new(input),
            pos: 0,
            state: St::Data,
            queue: VecDeque::new(),
            text: String::new(),
            finished: false,
            last_start_tag: String::new(),
            tag: TagBuilder::default(),
            attr_name: String::new(),
            attr_value: String::new(),
            attr_active: false,
            attr_value_start: None,
            record_starts: false,
            tag_starts: VecDeque::new(),
            comment: String::new(),
            temp: String::new(),
            pi_target: String::new(),
            pi_data: String::new(),
            doctype: DoctypeBuilder::default(),
            foreign: false,
            errors: Vec::new(),
        }
    }

    /// The 1-based line and column of the next unread character in the input, lines split
    /// at LF, CR LF and lone CR, columns counted in characters (Unicode scalar values).
    /// Saturates at `u32::MAX`.
    pub fn position(&mut self) -> (u32, u32) {
        self.input.line_column(self.pos)
    }

    /// Puts `text` in the input before the next unread character, as `document.write()` does at
    /// the insertion point. What was read already stays read. The text takes no place in the
    /// source: positions and error offsets are those of the original input.
    pub fn insert(&mut self, text: &str) {
        if self.finished || !self.queue.is_empty() {
            return;
        }
        self.input.insert(self.pos, text);
    }

    /// Records where the values of attributes whose name starts with `on` (event handler
    /// content attributes) start, for [`Tokenizer::take_attribute_starts`].
    pub fn record_attribute_starts(&mut self, record: bool) {
        self.record_starts = record;
    }

    /// The value starts of the oldest start tag emitted and not asked about yet (see
    /// [`Tokenizer::record_attribute_starts`]): call it once for each [`Token::StartTag`]
    /// [`Tokenizer::next_token`] returns, in order. Empty when nothing was recorded.
    pub fn take_attribute_starts(&mut self) -> Vec<AttributeStart> {
        self.tag_starts.pop_front().unwrap_or_default()
    }

    /// Sets whether the adjusted current node is outside the HTML namespace
    /// (the tree builder calls this before reading each token).
    pub fn set_foreign(&mut self, foreign: bool) {
        self.foreign = foreign;
    }

    /// Switches the text state (what the tree builder does after `<title>`, `<style>`, ...).
    pub fn set_state(&mut self, state: TextState) {
        self.state = match state {
            TextState::Data => St::Data,
            TextState::Rcdata => St::Rcdata,
            TextState::Rawtext => St::Rawtext,
            TextState::Script => St::Script,
            TextState::Plaintext => St::Plaintext,
        };
    }

    /// Byte offset in the input of the next unread character.
    pub fn offset(&self) -> usize {
        self.input.offset(self.pos)
    }

    /// Parse errors recorded so far (capped).
    pub fn take_errors(&mut self) -> Vec<ParseError> {
        std::mem::take(&mut self.errors)
    }

    /// The next token; [`Token::Eof`] forever once the input is exhausted.
    pub fn next_token(&mut self) -> Token {
        loop {
            if let Some(t) = self.queue.pop_front() {
                return t;
            }
            if self.finished {
                return Token::Eof;
            }
            self.step();
        }
    }

    /// Puts `text` after the input, for [`Tokenizer::next_available`].
    pub fn push(&mut self, text: &str) {
        self.input.insert(self.input.text().len(), text);
    }

    /// Sets aside the unread input: [`Tokenizer::push`] writes before it. `false` when nothing can
    /// be written any more.
    pub fn hold(&mut self) -> bool {
        let writes = !self.finished && self.queue.is_empty();
        if writes {
            self.input.hold(self.pos);
        }
        writes
    }

    /// Puts back what [`Tokenizer::hold`] set aside last.
    pub fn go_on(&mut self) {
        self.input.go_on();
    }

    /// The next token of an input that more may follow. `None` when what is there does not tell
    /// what comes next: the start of a tag, of a comment, of a character reference. Text comes in
    /// parts, as far as it goes.
    pub fn next_available(&mut self) -> Option<Token> {
        let mut mark = None;
        loop {
            if self.finished {
                self.finished = false;
                let Some(mark) = mark.take() else {
                    // In a CDATA section, after a token of its own.
                    self.queue.retain(|t| *t != Token::Eof);
                    continue;
                };
                // The end came inside of something: it is read again with what follows.
                let errors;
                (self.state, self.pos, self.temp, errors) = mark;
                self.errors.truncate(errors);
                self.queue.clear();
                self.text.clear();
                self.attr_name.clear();
                self.attr_value.clear();
                self.comment.clear();
                self.pi_target.clear();
                self.pi_data.clear();
                self.doctype = DoctypeBuilder::default();
                return None;
            }
            if let Some(t) = self.queue.pop_front() {
                return Some(t);
            }
            if self.state <= St::Plaintext {
                let rest = self.rest();
                let begins = matches!(rest.first(), None | Some(b'<' | b'&'));
                if begins && !self.text.is_empty() {
                    self.flush_text();
                    continue;
                }
                if !self.tells_enough() {
                    return None;
                }
                mark = Some((self.state, self.pos, self.temp.clone(), self.errors.len()));
            } else if mark.is_none() && self.rest().is_empty() {
                return None;
            }
            self.step();
        }
    }

    /// Whether the next step, which starts in one of the text states, would do the same with
    /// more input. What reads on to the end of the input notices that itself.
    fn tells_enough(&self) -> bool {
        match (self.rest(), self.state) {
            ([], _) => false,
            ([b'&', name @ ..], St::Data | St::Rcdata) => name
                .iter()
                .any(|b| !b.is_ascii_alphanumeric() && *b != b'#'),
            ([b'<', name @ ..], St::Data) => !name.is_empty(),
            ([b'<', name @ ..], _) => match name.first() {
                Some(b'/') => name.len() > self.last_start_tag.len() + 1,
                first => first.is_some(),
            },
            _ => true,
        }
    }

    // ---- low level helpers ----

    fn err(&mut self, message: &'static str) {
        if self.errors.len() < MAX_ERRORS {
            let offset = self.offset();
            self.errors.push(ParseError { offset, message });
        }
    }

    /// The input not read yet.
    fn rest(&self) -> &[u8] {
        &self.input.text().as_bytes()[self.pos..]
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn peek(&self) -> Option<char> {
        let &b = self.input.text().as_bytes().get(self.pos)?;
        if b.is_ascii() {
            Some(char::from(b))
        } else {
            self.input.text()[self.pos..].chars().next()
        }
    }

    /// Un-consumes `c` (a no-op for EOF).
    fn back(&mut self, c: Option<char>) {
        if let Some(c) = c {
            self.pos -= c.len_utf8();
        }
    }

    /// Whether the unread input starts with `s`, which is ASCII.
    fn starts_with(&self, s: &str, ci: bool) -> bool {
        self.rest().get(..s.len()).is_some_and(|start| {
            if ci {
                start.eq_ignore_ascii_case(s.as_bytes())
            } else {
                start == s.as_bytes()
            }
        })
    }

    fn flush_text(&mut self) {
        if !self.text.is_empty() {
            let t = std::mem::take(&mut self.text);
            self.queue.push_back(Token::Character(t));
        }
    }

    fn emit_char(&mut self, c: char) {
        self.text.push(c);
    }

    /// Consumes the next `run` bytes and returns them with `c`, the character before them,
    /// which was just consumed.
    fn take_run(&mut self, c: char, run: usize) -> std::ops::Range<usize> {
        let start = self.pos - c.len_utf8();
        self.pos += run;
        start..self.pos
    }

    /// Emits `c` and the characters after it up to the first of `stops`.
    fn emit_run<const N: usize>(&mut self, c: char, stops: [u8; N]) {
        let run = run_to(self.rest(), stops);
        let range = self.take_run(c, run);
        self.text.push_str(&self.input.text()[range]);
    }

    fn emit_token(&mut self, t: Token) {
        self.flush_text();
        self.queue.push_back(t);
    }

    fn eof(&mut self) {
        self.flush_text();
        self.queue.push_back(Token::Eof);
        self.finished = true;
    }

    // ---- tags ----

    fn start_tag(&mut self, is_end: bool) {
        self.tag = TagBuilder {
            is_end,
            ..TagBuilder::default()
        };
        self.attr_active = false;
        self.attr_value_start = None;
    }

    fn begin_attr(&mut self) {
        self.finish_attr();
        self.attr_active = true;
    }

    /// The next character starts the value of the current attribute.
    fn begin_attr_value(&mut self) {
        if self.record_starts
            && self.attr_active
            && !self.tag.is_end
            && self.attr_name.starts_with("on")
        {
            self.attr_value_start = Some(self.position());
        }
    }

    fn finish_attr(&mut self) {
        if !self.attr_active {
            return;
        }
        self.attr_active = false;
        let name = std::mem::take(&mut self.attr_name);
        let value = std::mem::take(&mut self.attr_value);
        let start = self.attr_value_start.take();
        if self.tag.is_end {
            return;
        }
        if self.tag.attrs.iter().any(|(n, _)| *n == name) {
            self.err("duplicate-attribute");
        } else if self.tag.attrs.len() >= MAX_ATTRS {
            self.err("too-many-attributes");
        } else {
            if let Some((line, column)) = start {
                self.tag.starts.push((name.clone(), line, column));
            }
            self.tag.attrs.push((name, value));
        }
    }

    fn emit_tag(&mut self) {
        self.finish_attr();
        let tag = std::mem::take(&mut self.tag);
        self.state = St::Data;
        if tag.is_end {
            self.emit_token(Token::EndTag { name: tag.name });
        } else {
            self.last_start_tag.clone_from(&tag.name);
            if self.record_starts {
                self.tag_starts.push_back(tag.starts);
            }
            self.emit_token(Token::StartTag {
                name: tag.name,
                attrs: tag.attrs,
                self_closing: tag.self_closing,
            });
        }
    }

    fn emit_comment(&mut self) {
        let c = std::mem::take(&mut self.comment);
        self.emit_token(Token::Comment(c));
        self.state = St::Data;
    }

    fn emit_pi(&mut self) {
        let target = std::mem::take(&mut self.pi_target);
        let data = std::mem::take(&mut self.pi_data);
        self.emit_token(Token::ProcessingInstruction { target, data });
        self.state = St::Data;
    }

    fn emit_doctype(&mut self, force_quirks: bool) {
        let mut d = std::mem::take(&mut self.doctype);
        d.force_quirks |= force_quirks;
        self.emit_token(Token::Doctype {
            name: d.name,
            public_id: d.public_id,
            system_id: d.system_id,
            force_quirks: d.force_quirks,
        });
        self.state = St::Data;
    }

    /// `<` seen in RCDATA/RAWTEXT/script data: is it an appropriate end tag?
    fn raw_less_than(&mut self) {
        let name = self.last_start_tag.as_bytes();
        let rest = self.rest();
        let ok = !name.is_empty()
            && rest.first() == Some(&b'/')
            && rest
                .get(1..1 + name.len())
                .is_some_and(|found| found.eq_ignore_ascii_case(name))
            && rest
                .get(1 + name.len())
                .is_some_and(|&b| ends_name(b) && b != b'\0');
        if ok {
            self.pos += 1 + name.len();
            self.start_tag(true);
            self.tag.name = self.last_start_tag.clone();
            self.state = St::TagName;
        } else {
            self.emit_char('<');
        }
    }

    // ---- character references ----

    /// Called after `&` was consumed. Returns the text to emit in its place and
    /// advances past whatever was consumed.
    fn char_ref(&mut self, in_attr: bool) -> Cow<'static, str> {
        match self.peek() {
            Some('#') => self.numeric_ref(),
            Some(c) if c.is_ascii_alphanumeric() => self.named_ref(in_attr),
            _ => Cow::Borrowed("&"),
        }
    }

    fn numeric_ref(&mut self) -> Cow<'static, str> {
        let save = self.pos;
        self.pos += 1; // '#'
        let hex = matches!(self.peek(), Some('x' | 'X'));
        if hex {
            self.pos += 1;
        }
        let radix = if hex { 16 } else { 10 };
        let mut value: u32 = 0;
        let mut any = false;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(radix)) {
            any = true;
            value = value.saturating_mul(radix).saturating_add(d);
            self.pos += 1;
        }
        if !any {
            self.pos = save;
            self.err("absence-of-digits-in-numeric-character-reference");
            return Cow::Borrowed("&");
        }
        if self.peek() == Some(';') {
            self.pos += 1;
        } else {
            self.err("missing-semicolon-after-character-reference");
        }
        let c = match value {
            0 => {
                self.err("null-character-reference");
                '\u{fffd}'
            }
            0x80..=0x9f => entities::c1_replacement(value).unwrap_or('\u{fffd}'),
            0xd800..=0xdfff => {
                self.err("surrogate-character-reference");
                '\u{fffd}'
            }
            v if v > 0x10ffff => {
                self.err("character-reference-outside-unicode-range");
                '\u{fffd}'
            }
            v => char::from_u32(v).unwrap_or('\u{fffd}'),
        };
        Cow::Owned(c.to_string())
    }

    fn named_ref(&mut self, in_attr: bool) -> Cow<'static, str> {
        // The candidate is the alphanumeric run (capped at the longest table
        // name) plus a `;` directly after it; the longest table key that is a
        // prefix of it wins, as in the spec's "longest match" rule.
        let rest = self.rest();
        let run = rest
            .iter()
            .take(entities::MAX_NAME_LEN)
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        let semicolon = run < entities::MAX_NAME_LEN && rest.get(run) == Some(&b';');
        let start = self.pos;
        let cand = start..start + run + usize::from(semicolon);
        for l in (2..=cand.len()).rev() {
            let key = &self.input.text()[start..start + l];
            let Some(v) = entities::lookup(key) else {
                continue;
            };
            if !key.ends_with(';') {
                let after = self.rest().get(l).copied();
                if in_attr && after.is_some_and(|b| b == b'=' || b.is_ascii_alphanumeric()) {
                    return Cow::Borrowed("&");
                }
                self.err("missing-semicolon-after-character-reference");
            }
            self.pos += l;
            return Cow::Borrowed(v);
        }
        if semicolon {
            self.err("unknown-named-character-reference");
        }
        Cow::Borrowed("&")
    }

    // ---- script data states ----

    /// `<` consumed in an escaped state: a letter starts the double-escape
    /// check, anything else may be the appropriate end tag.
    fn escaped_less_than(&mut self) {
        if self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.emit_char('<');
            self.temp.clear();
            self.state = St::ScriptDoubleEscapeStart;
        } else {
            self.state = St::ScriptEscaped;
            self.raw_less_than();
        }
    }

    /// `<` consumed in a double-escaped state.
    fn double_escaped_less_than(&mut self) {
        self.emit_char('<');
        if self.peek() == Some('/') {
            self.pos += 1;
            self.emit_char('/');
            self.temp.clear();
            self.state = St::ScriptDoubleEscapeEnd;
        }
    }

    fn eof_in_script(&mut self) {
        self.err("eof-in-script-html-comment-like-text");
        self.eof();
    }

    fn step_script(&mut self) {
        let c = self.next();
        match self.state {
            St::Script => match c {
                Some('<') => {
                    if self.peek() == Some('!') {
                        self.pos += 1;
                        self.text.push_str("<!");
                        self.state = St::ScriptEscapeStart;
                    } else {
                        self.raw_less_than();
                    }
                }
                Some('\0') => self.emit_char('\u{fffd}'),
                Some(c) => self.emit_run(c, [b'<', 0]),
                None => self.eof(),
            },
            St::ScriptEscapeStart | St::ScriptEscapeStartDash => match c {
                Some('-') => {
                    self.emit_char('-');
                    self.state = if self.state == St::ScriptEscapeStart {
                        St::ScriptEscapeStartDash
                    } else {
                        St::ScriptEscapedDashDash
                    };
                }
                _ => {
                    self.back(c);
                    self.state = St::Script;
                }
            },
            St::ScriptEscaped => match c {
                Some('-') => {
                    self.emit_char('-');
                    self.state = St::ScriptEscapedDash;
                }
                Some('<') => self.escaped_less_than(),
                Some('\0') => self.emit_char('\u{fffd}'),
                Some(c) => self.emit_run(c, [b'-', b'<', 0]),
                None => self.eof_in_script(),
            },
            St::ScriptEscapedDash | St::ScriptEscapedDashDash => {
                let dash_dash = self.state == St::ScriptEscapedDashDash;
                match c {
                    Some('-') => {
                        self.emit_char('-');
                        self.state = St::ScriptEscapedDashDash;
                    }
                    Some('<') => self.escaped_less_than(),
                    Some('>') if dash_dash => {
                        self.emit_char('>');
                        self.state = St::Script;
                    }
                    Some('\0') => {
                        self.emit_char('\u{fffd}');
                        self.state = St::ScriptEscaped;
                    }
                    Some(c) => {
                        self.emit_char(c);
                        self.state = St::ScriptEscaped;
                    }
                    None => self.eof_in_script(),
                }
            }
            St::ScriptDoubleEscapeStart | St::ScriptDoubleEscapeEnd => {
                let start = self.state == St::ScriptDoubleEscapeStart;
                match c {
                    Some(ch) if is_ws(ch) || ch == '/' || ch == '>' => {
                        let is_script = self.temp == "script";
                        // start: "script" -> double escaped, else escaped.
                        // end: "script" -> escaped, else double escaped.
                        self.state = match (start, is_script) {
                            (true, true) | (false, false) => St::ScriptDoubleEscaped,
                            _ => St::ScriptEscaped,
                        };
                        self.emit_char(ch);
                    }
                    Some(ch) if ch.is_ascii_alphabetic() => {
                        if self.temp.len() < 16 {
                            self.temp.push(ch.to_ascii_lowercase());
                        }
                        self.emit_char(ch);
                    }
                    _ => {
                        self.back(c);
                        self.state = if start {
                            St::ScriptEscaped
                        } else {
                            St::ScriptDoubleEscaped
                        };
                    }
                }
            }
            St::ScriptDoubleEscaped => match c {
                Some('-') => {
                    self.emit_char('-');
                    self.state = St::ScriptDoubleEscapedDash;
                }
                Some('<') => self.double_escaped_less_than(),
                Some('\0') => self.emit_char('\u{fffd}'),
                Some(c) => self.emit_run(c, [b'-', b'<', 0]),
                None => self.eof_in_script(),
            },
            _ => {
                // ScriptDoubleEscapedDash / ScriptDoubleEscapedDashDash
                let dash_dash = self.state == St::ScriptDoubleEscapedDashDash;
                match c {
                    Some('-') => {
                        self.emit_char('-');
                        self.state = St::ScriptDoubleEscapedDashDash;
                    }
                    Some('<') => {
                        self.state = St::ScriptDoubleEscaped;
                        self.double_escaped_less_than();
                    }
                    Some('>') if dash_dash => {
                        self.emit_char('>');
                        self.state = St::Script;
                    }
                    Some('\0') => {
                        self.emit_char('\u{fffd}');
                        self.state = St::ScriptDoubleEscaped;
                    }
                    Some(c) => {
                        self.emit_char(c);
                        self.state = St::ScriptDoubleEscaped;
                    }
                    None => self.eof_in_script(),
                }
            }
        }
    }

    // ---- the state machine ----

    fn step(&mut self) {
        match self.state {
            St::Data => match self.next() {
                Some('&') => {
                    let s = self.char_ref(false);
                    self.text.push_str(&s);
                }
                Some('<') => self.state = St::TagOpen,
                Some('\0') if self.foreign => self.emit_token(Token::Null),
                Some(c) => self.emit_run(c, [b'<', b'&', 0]),
                None => self.eof(),
            },
            St::Rcdata => match self.next() {
                Some('&') => {
                    let s = self.char_ref(false);
                    self.text.push_str(&s);
                }
                Some('<') => self.raw_less_than(),
                Some('\0') => self.emit_char('\u{fffd}'),
                Some(c) => self.emit_run(c, [b'<', b'&', 0]),
                None => self.eof(),
            },
            St::Rawtext => match self.next() {
                Some('<') => self.raw_less_than(),
                Some('\0') => self.emit_char('\u{fffd}'),
                Some(c) => self.emit_run(c, [b'<', 0]),
                None => self.eof(),
            },
            St::Script
            | St::ScriptEscapeStart
            | St::ScriptEscapeStartDash
            | St::ScriptEscaped
            | St::ScriptEscapedDash
            | St::ScriptEscapedDashDash
            | St::ScriptDoubleEscapeStart
            | St::ScriptDoubleEscaped
            | St::ScriptDoubleEscapedDash
            | St::ScriptDoubleEscapedDashDash
            | St::ScriptDoubleEscapeEnd => self.step_script(),
            St::Plaintext => match self.next() {
                Some('\0') => self.emit_char('\u{fffd}'),
                Some(c) => self.emit_run(c, [0]),
                None => self.eof(),
            },
            St::TagOpen => {
                let c = self.next();
                match c {
                    Some('!') => self.state = St::MarkupDeclOpen,
                    Some('/') => self.state = St::EndTagOpen,
                    Some(ch) if ch.is_ascii_alphabetic() => {
                        self.start_tag(false);
                        self.back(c);
                        self.state = St::TagName;
                    }
                    Some('?') => {
                        self.pi_target.clear();
                        self.pi_data.clear();
                        self.state = St::PiOpen;
                    }
                    None => {
                        self.emit_char('<');
                        self.eof();
                    }
                    Some(_) => {
                        self.err("invalid-first-character-of-tag-name");
                        self.emit_char('<');
                        self.back(c);
                        self.state = St::Data;
                    }
                }
            }
            St::EndTagOpen => {
                let c = self.next();
                match c {
                    Some(ch) if ch.is_ascii_alphabetic() => {
                        self.start_tag(true);
                        self.back(c);
                        self.state = St::TagName;
                    }
                    Some('>') => {
                        self.err("missing-end-tag-name");
                        self.state = St::Data;
                    }
                    None => {
                        self.text.push_str("</");
                        self.eof();
                    }
                    Some(_) => {
                        self.err("invalid-first-character-of-tag-name");
                        self.comment.clear();
                        self.back(c);
                        self.state = St::BogusComment;
                    }
                }
            }
            St::TagName => match self.next() {
                Some(c) if is_ws(c) => self.state = St::BeforeAttrName,
                Some('/') => self.state = St::SelfClosing,
                Some('>') => self.emit_tag(),
                Some('\0') => self.tag.name.push('\u{fffd}'),
                Some(c) => {
                    let run = short_run(self.rest(), ends_name);
                    let range = self.take_run(c, run);
                    let name = &mut self.tag.name;
                    let start = name.len();
                    name.push_str(&self.input.text()[range]);
                    name[start..].make_ascii_lowercase();
                }
                None => {
                    self.err("eof-in-tag");
                    self.eof();
                }
            },
            St::BeforeAttrName => {
                let c = self.next();
                match c {
                    Some(ch) if is_ws(ch) => {}
                    Some('/' | '>') | None => {
                        self.back(c);
                        self.state = St::AfterAttrName;
                    }
                    Some('=') => {
                        self.err("unexpected-equals-sign-before-attribute-name");
                        self.begin_attr();
                        self.attr_name.push('=');
                        self.state = St::AttrName;
                    }
                    Some(_) => {
                        self.begin_attr();
                        self.back(c);
                        self.state = St::AttrName;
                    }
                }
            }
            St::AttrName => {
                let c = self.next();
                match c {
                    Some(ch) if is_ws(ch) => {
                        self.back(c);
                        self.state = St::AfterAttrName;
                    }
                    Some('/' | '>') | None => {
                        self.back(c);
                        self.state = St::AfterAttrName;
                    }
                    Some('=') => self.state = St::BeforeAttrValue,
                    Some('\0') => self.attr_name.push('\u{fffd}'),
                    Some(ch) => {
                        let run = short_run(self.rest(), |b| ends_name(b) || b == b'=');
                        let range = self.take_run(ch, run);
                        let name = &mut self.attr_name;
                        let start = name.len();
                        name.push_str(&self.input.text()[range]);
                        name[start..].make_ascii_lowercase();
                    }
                }
            }
            St::AfterAttrName => {
                let c = self.next();
                match c {
                    Some(ch) if is_ws(ch) => {}
                    Some('/') => self.state = St::SelfClosing,
                    Some('=') => self.state = St::BeforeAttrValue,
                    Some('>') => self.emit_tag(),
                    None => {
                        self.err("eof-in-tag");
                        self.eof();
                    }
                    Some(_) => {
                        self.begin_attr();
                        self.back(c);
                        self.state = St::AttrName;
                    }
                }
            }
            St::BeforeAttrValue => {
                let c = self.next();
                match c {
                    Some(ch) if is_ws(ch) => {}
                    Some('"') => {
                        self.begin_attr_value();
                        self.state = St::AttrValueDq;
                    }
                    Some('\'') => {
                        self.begin_attr_value();
                        self.state = St::AttrValueSq;
                    }
                    Some('>') => {
                        self.err("missing-attribute-value");
                        self.emit_tag();
                    }
                    _ => {
                        self.back(c);
                        self.begin_attr_value();
                        self.state = St::AttrValueUnq;
                    }
                }
            }
            St::AttrValueDq | St::AttrValueSq => {
                let quote = if self.state == St::AttrValueDq {
                    '"'
                } else {
                    '\''
                };
                match self.next() {
                    Some(c) if c == quote => self.state = St::AfterAttrValueQuoted,
                    Some('&') => {
                        let s = self.char_ref(true);
                        self.attr_value.push_str(&s);
                    }
                    Some('\0') => self.attr_value.push('\u{fffd}'),
                    Some(c) => {
                        let run = run_to(self.rest(), [quote as u8, b'&', 0]);
                        let range = self.take_run(c, run);
                        self.attr_value.push_str(&self.input.text()[range]);
                    }
                    None => {
                        self.err("eof-in-tag");
                        self.eof();
                    }
                }
            }
            St::AttrValueUnq => match self.next() {
                Some(c) if is_ws(c) => self.state = St::BeforeAttrName,
                Some('&') => {
                    let s = self.char_ref(true);
                    self.attr_value.push_str(&s);
                }
                Some('>') => self.emit_tag(),
                Some('\0') => self.attr_value.push('\u{fffd}'),
                Some(c) => {
                    let run = short_run(self.rest(), |b| {
                        matches!(b, b'\t' | b'\n' | b'\x0c' | b' ' | b'&' | b'>' | b'\0')
                    });
                    let range = self.take_run(c, run);
                    self.attr_value.push_str(&self.input.text()[range]);
                }
                None => {
                    self.err("eof-in-tag");
                    self.eof();
                }
            },
            St::AfterAttrValueQuoted => {
                let c = self.next();
                match c {
                    Some(ch) if is_ws(ch) => self.state = St::BeforeAttrName,
                    Some('/') => self.state = St::SelfClosing,
                    Some('>') => self.emit_tag(),
                    None => {
                        self.err("eof-in-tag");
                        self.eof();
                    }
                    Some(_) => {
                        self.err("missing-whitespace-between-attributes");
                        self.back(c);
                        self.state = St::BeforeAttrName;
                    }
                }
            }
            St::SelfClosing => {
                let c = self.next();
                match c {
                    Some('>') => {
                        self.tag.self_closing = true;
                        self.emit_tag();
                    }
                    None => {
                        self.err("eof-in-tag");
                        self.eof();
                    }
                    Some(_) => {
                        self.err("unexpected-solidus-in-tag");
                        self.back(c);
                        self.state = St::BeforeAttrName;
                    }
                }
            }
            St::PiOpen => {
                let c = self.next();
                match c {
                    Some(ch) if ch.is_ascii_alphabetic() || ch == '_' => {
                        self.back(c);
                        self.state = St::PiTarget;
                    }
                    None => {
                        self.err("eof-in-processing-instruction");
                        self.eof();
                    }
                    Some(_) => {
                        self.err("invalid-first-character-of-processing-instruction-target");
                        let target = std::mem::take(&mut self.pi_target);
                        self.comment = format!("?{target}");
                        self.back(c);
                        self.state = St::BogusComment;
                    }
                }
            }
            St::PiTarget => {
                let c = self.next();
                match c {
                    Some(ch) if is_ws(ch) || ch == '?' || ch == '>' => {
                        let target = std::mem::take(&mut self.pi_target);
                        if target.eq_ignore_ascii_case("xml")
                            || target.eq_ignore_ascii_case("xml-stylesheet")
                        {
                            self.err("disallowed-processing-instruction-target");
                            self.comment = format!("?{target}");
                            self.back(c);
                            self.state = St::BogusComment;
                        } else {
                            self.pi_target = target;
                            self.pi_data.clear();
                            self.back(c);
                            self.state = St::AfterPiTarget;
                        }
                    }
                    Some(ch) if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' => {
                        self.pi_target.push(ch);
                    }
                    None => {
                        self.err("eof-in-processing-instruction");
                        self.eof();
                    }
                    Some(_) => {
                        self.err("invalid-processing-instruction-target");
                        let target = std::mem::take(&mut self.pi_target);
                        self.comment = format!("?{target}");
                        self.back(c);
                        self.state = St::BogusComment;
                    }
                }
            }
            St::AfterPiTarget => {
                let c = self.next();
                match c {
                    Some(ch) if is_ws(ch) => {}
                    _ => {
                        self.back(c);
                        self.state = St::PiData;
                    }
                }
            }
            St::PiData => match self.next() {
                Some('?') => self.state = St::PiQuestionable,
                Some('>') => self.emit_pi(),
                Some('\0') => self.pi_data.push('\u{fffd}'),
                Some(c) => {
                    let run = run_to(self.rest(), *b"?>\0");
                    let range = self.take_run(c, run);
                    self.pi_data.push_str(&self.input.text()[range]);
                }
                None => {
                    self.err("eof-in-processing-instruction");
                    self.eof();
                }
            },
            St::PiQuestionable => match self.next() {
                Some('>') => self.emit_pi(),
                Some(c) => {
                    self.pi_data.push('?');
                    self.back(Some(c));
                    self.state = St::PiData;
                }
                None => {
                    self.err("eof-in-processing-instruction");
                    self.eof();
                }
            },
            St::BogusComment => match self.next() {
                Some('>') => self.emit_comment(),
                Some('\0') => self.comment.push('\u{fffd}'),
                Some(c) => {
                    let run = run_to(self.rest(), [b'>', 0]);
                    let range = self.take_run(c, run);
                    self.comment.push_str(&self.input.text()[range]);
                }
                None => {
                    self.emit_comment();
                    self.eof();
                }
            },
            St::MarkupDeclOpen => {
                if self.starts_with("--", false) {
                    self.pos += 2;
                    self.comment.clear();
                    self.state = St::CommentStart;
                } else if self.starts_with("DOCTYPE", true) {
                    self.pos += 7;
                    self.state = St::Doctype;
                } else if self.starts_with("[CDATA[", false) && self.foreign {
                    self.pos += 7;
                    self.state = St::CdataSection;
                } else {
                    if self.starts_with("[CDATA[", false) {
                        self.err("cdata-in-html-content");
                    } else {
                        self.err("incorrectly-opened-comment");
                    }
                    self.comment.clear();
                    self.state = St::BogusComment;
                }
            }
            St::CdataSection => match self.next() {
                Some(']') => self.state = St::CdataSectionBracket,
                Some('\0') => {
                    // A NULL is handled by the tree construction stage as
                    // part of the foreign content rules (section 13.2.5.69),
                    // and does not set the frameset-ok flag there.
                    self.emit_token(Token::Null);
                }
                Some(c) => self.emit_run(c, [b']', 0]),
                None => {
                    self.err("eof-in-cdata");
                    self.eof();
                }
            },
            St::CdataSectionBracket => match self.next() {
                Some(']') => self.state = St::CdataSectionEnd,
                other => {
                    // EOF is handled like any other character here: emit the
                    // `]`, then the CDATA section state reports the error.
                    self.emit_char(']');
                    self.back(other);
                    self.state = St::CdataSection;
                }
            },
            St::CdataSectionEnd => match self.next() {
                Some(']') => self.emit_char(']'),
                Some('>') => self.state = St::Data,
                other => {
                    self.emit_char(']');
                    self.emit_char(']');
                    self.back(other);
                    self.state = St::CdataSection;
                }
            },
            St::CommentStart => {
                let c = self.next();
                match c {
                    Some('-') => self.state = St::CommentStartDash,
                    Some('>') => {
                        self.err("abrupt-closing-of-empty-comment");
                        self.emit_comment();
                    }
                    _ => {
                        self.back(c);
                        self.state = St::Comment;
                    }
                }
            }
            St::CommentStartDash => {
                let c = self.next();
                match c {
                    Some('-') => self.state = St::CommentEnd,
                    Some('>') => {
                        self.err("abrupt-closing-of-empty-comment");
                        self.emit_comment();
                    }
                    None => {
                        self.err("eof-in-comment");
                        self.emit_comment();
                        self.eof();
                    }
                    Some(_) => {
                        self.comment.push('-');
                        self.back(c);
                        self.state = St::Comment;
                    }
                }
            }
            St::Comment => match self.next() {
                Some('-') => self.state = St::CommentEndDash,
                Some('\0') => self.comment.push('\u{fffd}'),
                Some(c) => {
                    let run = run_to(self.rest(), [b'-', 0]);
                    let range = self.take_run(c, run);
                    self.comment.push_str(&self.input.text()[range]);
                }
                None => {
                    self.err("eof-in-comment");
                    self.emit_comment();
                    self.eof();
                }
            },
            St::CommentEndDash => {
                let c = self.next();
                match c {
                    Some('-') => self.state = St::CommentEnd,
                    None => {
                        self.err("eof-in-comment");
                        self.emit_comment();
                        self.eof();
                    }
                    Some(_) => {
                        self.comment.push('-');
                        self.back(c);
                        self.state = St::Comment;
                    }
                }
            }
            St::CommentEnd => {
                let c = self.next();
                match c {
                    Some('>') => self.emit_comment(),
                    Some('!') => self.state = St::CommentEndBang,
                    Some('-') => self.comment.push('-'),
                    None => {
                        self.err("eof-in-comment");
                        self.emit_comment();
                        self.eof();
                    }
                    Some(_) => {
                        self.comment.push_str("--");
                        self.back(c);
                        self.state = St::Comment;
                    }
                }
            }
            St::CommentEndBang => {
                let c = self.next();
                match c {
                    Some('-') => {
                        self.comment.push_str("--!");
                        self.state = St::CommentEndDash;
                    }
                    Some('>') => {
                        self.err("incorrectly-closed-comment");
                        self.emit_comment();
                    }
                    None => {
                        self.err("eof-in-comment");
                        self.emit_comment();
                        self.eof();
                    }
                    Some(_) => {
                        self.comment.push_str("--!");
                        self.back(c);
                        self.state = St::Comment;
                    }
                }
            }
            _ => self.step_doctype(),
        }
    }

    fn doctype_eof(&mut self) {
        self.err("eof-in-doctype");
        self.emit_doctype(true);
        self.eof();
    }

    fn step_doctype(&mut self) {
        let c = self.next();
        match self.state {
            St::Doctype => match c {
                Some(ch) if is_ws(ch) => self.state = St::BeforeDoctypeName,
                None => {
                    self.doctype = DoctypeBuilder::default();
                    self.doctype_eof();
                }
                Some(_) => {
                    self.err("missing-whitespace-before-doctype-name");
                    self.back(c);
                    self.state = St::BeforeDoctypeName;
                }
            },
            St::BeforeDoctypeName => match c {
                Some(ch) if is_ws(ch) => {}
                Some('>') => {
                    self.err("missing-doctype-name");
                    self.doctype = DoctypeBuilder {
                        force_quirks: true,
                        ..Default::default()
                    };
                    self.emit_doctype(true);
                }
                None => {
                    self.doctype = DoctypeBuilder::default();
                    self.doctype_eof();
                }
                Some(ch) => {
                    let ch = if ch == '\0' {
                        '\u{fffd}'
                    } else {
                        ch.to_ascii_lowercase()
                    };
                    self.doctype = DoctypeBuilder {
                        name: Some(ch.to_string()),
                        ..Default::default()
                    };
                    self.state = St::DoctypeName;
                }
            },
            St::DoctypeName => match c {
                Some(ch) if is_ws(ch) => self.state = St::AfterDoctypeName,
                Some('>') => self.emit_doctype(false),
                Some(ch) => {
                    let ch = if ch == '\0' {
                        '\u{fffd}'
                    } else {
                        ch.to_ascii_lowercase()
                    };
                    self.doctype.name.get_or_insert_with(String::new).push(ch);
                }
                None => self.doctype_eof(),
            },
            St::AfterDoctypeName => match c {
                Some(ch) if is_ws(ch) => {}
                Some('>') => self.emit_doctype(false),
                None => self.doctype_eof(),
                Some(_) => {
                    self.back(c);
                    if self.starts_with("PUBLIC", true) {
                        self.pos += 6;
                        self.state = St::AfterDoctypePublicKw;
                    } else if self.starts_with("SYSTEM", true) {
                        self.pos += 6;
                        self.state = St::AfterDoctypeSystemKw;
                    } else {
                        self.err("invalid-character-sequence-after-doctype-name");
                        self.doctype.force_quirks = true;
                        self.state = St::BogusDoctype;
                    }
                }
            },
            St::AfterDoctypePublicKw | St::BeforeDoctypePublicId => match c {
                Some(ch) if is_ws(ch) => {
                    if self.state == St::AfterDoctypePublicKw {
                        self.state = St::BeforeDoctypePublicId;
                    }
                }
                Some('"') => {
                    self.doctype.public_id = Some(String::new());
                    self.state = St::PublicIdDq;
                }
                Some('\'') => {
                    self.doctype.public_id = Some(String::new());
                    self.state = St::PublicIdSq;
                }
                _ => self.doctype_missing_quote(c),
            },
            St::PublicIdDq | St::PublicIdSq => {
                let quote = if self.state == St::PublicIdDq {
                    '"'
                } else {
                    '\''
                };
                match c {
                    Some(ch) if ch == quote => self.state = St::AfterDoctypePublicId,
                    Some('>') => {
                        self.err("abrupt-doctype-public-identifier");
                        self.emit_doctype(true);
                    }
                    Some(ch) => {
                        let ch = if ch == '\0' { '\u{fffd}' } else { ch };
                        self.doctype
                            .public_id
                            .get_or_insert_with(String::new)
                            .push(ch);
                    }
                    None => self.doctype_eof(),
                }
            }
            St::AfterDoctypePublicId | St::BetweenPubSys => match c {
                Some(ch) if is_ws(ch) => self.state = St::BetweenPubSys,
                Some('>') => self.emit_doctype(false),
                Some('"') => {
                    self.doctype.system_id = Some(String::new());
                    self.state = St::SystemIdDq;
                }
                Some('\'') => {
                    self.doctype.system_id = Some(String::new());
                    self.state = St::SystemIdSq;
                }
                _ => self.doctype_missing_quote(c),
            },
            St::AfterDoctypeSystemKw | St::BeforeDoctypeSystemId => match c {
                Some(ch) if is_ws(ch) => {
                    if self.state == St::AfterDoctypeSystemKw {
                        self.state = St::BeforeDoctypeSystemId;
                    }
                }
                Some('"') => {
                    self.doctype.system_id = Some(String::new());
                    self.state = St::SystemIdDq;
                }
                Some('\'') => {
                    self.doctype.system_id = Some(String::new());
                    self.state = St::SystemIdSq;
                }
                _ => self.doctype_missing_quote(c),
            },
            St::SystemIdDq | St::SystemIdSq => {
                let quote = if self.state == St::SystemIdDq {
                    '"'
                } else {
                    '\''
                };
                match c {
                    Some(ch) if ch == quote => self.state = St::AfterDoctypeSystemId,
                    Some('>') => {
                        self.err("abrupt-doctype-system-identifier");
                        self.emit_doctype(true);
                    }
                    Some(ch) => {
                        let ch = if ch == '\0' { '\u{fffd}' } else { ch };
                        self.doctype
                            .system_id
                            .get_or_insert_with(String::new)
                            .push(ch);
                    }
                    None => self.doctype_eof(),
                }
            }
            St::AfterDoctypeSystemId => match c {
                Some(ch) if is_ws(ch) => {}
                Some('>') => self.emit_doctype(false),
                None => self.doctype_eof(),
                Some(_) => {
                    self.err("unexpected-character-after-doctype-system-identifier");
                    self.back(c);
                    self.state = St::BogusDoctype;
                }
            },
            _ => match c {
                // BogusDoctype
                Some('>') => self.emit_doctype(false),
                Some(_) => {}
                None => {
                    self.emit_doctype(false);
                    self.eof();
                }
            },
        }
    }

    /// Shared tail of the "missing quote before identifier" cases.
    fn doctype_missing_quote(&mut self, c: Option<char>) {
        match c {
            Some('>') => {
                self.err("missing-doctype-identifier");
                self.emit_doctype(true);
            }
            None => self.doctype_eof(),
            Some(_) => {
                self.err("missing-quote-before-doctype-identifier");
                self.doctype.force_quirks = true;
                self.back(c);
                self.state = St::BogusDoctype;
            }
        }
    }
}

impl Iterator for Tokenizer {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        match self.next_token() {
            Token::Eof => None,
            t => Some(t),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(s: &str) -> Vec<Token> {
        Tokenizer::new(s).collect()
    }

    fn text(s: &str) -> Token {
        Token::Character(s.to_string())
    }

    fn start(name: &str, attrs: &[(&str, &str)]) -> Token {
        Token::StartTag {
            name: name.to_string(),
            attrs: attrs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            self_closing: false,
        }
    }

    #[test]
    fn simple_tags_and_text() {
        assert_eq!(
            toks("a<B Class=x>b</B>"),
            vec![
                text("a"),
                start("b", &[("class", "x")]),
                text("b"),
                Token::EndTag { name: "b".into() }
            ]
        );
    }

    #[test]
    fn attribute_quoting_and_duplicates() {
        let t = toks("<a x=\"1\" y='2' z=3 x=4 w>");
        assert_eq!(
            t,
            vec![start("a", &[("x", "1"), ("y", "2"), ("z", "3"), ("w", "")])]
        );
    }

    #[test]
    fn self_closing_flag() {
        match &toks("<br/>")[0] {
            Token::StartTag { self_closing, .. } => assert!(*self_closing),
            t => panic!("{t:?}"),
        }
    }

    #[test]
    fn comments() {
        assert_eq!(toks("<!--x-->"), vec![Token::Comment("x".into())]);
        assert_eq!(toks("<!-->"), vec![Token::Comment(String::new())]);
        assert_eq!(toks("<!--->"), vec![Token::Comment(String::new())]);
        assert_eq!(toks("<!--a--!>"), vec![Token::Comment("a".into())]);
        assert_eq!(toks("<!--a"), vec![Token::Comment("a".into())]);
        assert_eq!(toks("<?xml x ?>"), vec![Token::Comment("?xml x ?".into())]);
        assert_eq!(
            toks("<![CDATA[x]]>"),
            vec![Token::Comment("[CDATA[x]]".into())]
        );
        assert_eq!(toks("<!--a-b--c-->"), vec![Token::Comment("a-b--c".into())]);
    }

    #[test]
    fn doctype_variants() {
        assert_eq!(
            toks("<!DOCTYPE html>"),
            vec![Token::Doctype {
                name: Some("html".into()),
                public_id: None,
                system_id: None,
                force_quirks: false
            }]
        );
        assert_eq!(
            toks("<!doctype HTML PUBLIC \"-//W3C//DTD\" 'sys'>"),
            vec![Token::Doctype {
                name: Some("html".into()),
                public_id: Some("-//W3C//DTD".into()),
                system_id: Some("sys".into()),
                force_quirks: false
            }]
        );
        match &toks("<!DOCTYPE>")[0] {
            Token::Doctype {
                name: None,
                force_quirks: true,
                ..
            } => {}
            t => panic!("{t:?}"),
        }
    }

    #[test]
    fn character_references() {
        assert_eq!(toks("&amp;&lt;&gt;&quot;&apos;"), vec![text("&<>\"'")]);
        assert_eq!(toks("&copy&reg;&nbsp"), vec![text("\u{a9}\u{ae}\u{a0}")]);
        assert_eq!(toks("&#65;&#x42;&#X43"), vec![text("ABC")]);
        assert_eq!(
            toks("&#0;&#xD800;&#x110000;"),
            vec![text("\u{fffd}\u{fffd}\u{fffd}")]
        );
        assert_eq!(toks("&#x80;&#150;"), vec![text("\u{20ac}\u{2013}")]);
        assert_eq!(toks("&hellip;&unknown;&"), vec![text("\u{2026}&unknown;&")]);
        assert_eq!(toks("&ampx;"), vec![text("&x;")]);
        assert_eq!(toks("&#;&#x;"), vec![text("&#;&#x;")]);
        assert_eq!(toks("&hellip &mdash"), vec![text("&hellip &mdash")]);
    }

    #[test]
    fn attribute_value_reference_exception() {
        assert_eq!(
            toks("<a href=\"?a=1&copy=2&amp;b&copy;\">"),
            vec![start("a", &[("href", "?a=1&copy=2&b\u{a9}")])]
        );
    }

    #[test]
    fn crlf_normalised() {
        assert_eq!(toks("a\r\nb\rc"), vec![text("a\nb\nc")]);
    }

    #[test]
    fn rcdata_and_rawtext() {
        let mut t = Tokenizer::new("<b>&amp;</TITLE>x");
        t.last_start_tag = "title".into();
        t.set_state(TextState::Rcdata);
        let v: Vec<_> = t.collect();
        assert_eq!(
            v,
            vec![
                text("<b>&"),
                Token::EndTag {
                    name: "title".into()
                },
                text("x")
            ]
        );

        let mut t = Tokenizer::new("<b>&amp;</styles></style >");
        t.last_start_tag = "style".into();
        t.set_state(TextState::Rawtext);
        let v: Vec<_> = t.collect();
        assert_eq!(
            v,
            vec![
                text("<b>&amp;</styles>"),
                Token::EndTag {
                    name: "style".into()
                }
            ]
        );
    }

    #[test]
    fn plaintext_never_ends() {
        let mut t = Tokenizer::new("<b></plaintext>");
        t.set_state(TextState::Plaintext);
        assert_eq!(t.collect::<Vec<_>>(), vec![text("<b></plaintext>")]);
    }

    #[test]
    fn eof_in_tag_drops_tag() {
        assert_eq!(toks("a<div class=\"x"), vec![text("a")]);
        assert_eq!(toks("<"), vec![text("<")]);
        assert_eq!(toks("</"), vec![text("</")]);
    }

    #[test]
    fn bogus_end_tag_is_comment() {
        assert_eq!(toks("</3>"), vec![Token::Comment("3".into())]);
        assert!(toks("</>").is_empty());
    }

    #[test]
    fn errors_have_offsets() {
        let mut t = Tokenizer::new("ab&#;");
        let _: Vec<_> = (&mut t).collect();
        let e = t.take_errors();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].offset, 3);
    }

    /// Tokenizes `s` as script data after a `<script>` start tag.
    fn script(s: &str) -> Vec<Token> {
        let mut t = Tokenizer::new(s);
        t.last_start_tag = "script".into();
        t.set_state(TextState::Script);
        t.collect()
    }

    fn end(name: &str) -> Token {
        Token::EndTag { name: name.into() }
    }

    #[test]
    fn script_plain_and_less_than() {
        assert_eq!(script("a<b</script>"), vec![text("a<b"), end("script")]);
        assert_eq!(
            script("a</scriptx></SCRIPT >"),
            vec![text("a</scriptx>"), end("script")]
        );
        assert_eq!(script("<!x</script>"), vec![text("<!x"), end("script")]);
        assert_eq!(script("<!-x</script>"), vec![text("<!-x"), end("script")]);
    }

    #[test]
    fn script_escaped_ends_at_end_tag() {
        // Escaped (not double escaped): the end tag still closes the script.
        assert_eq!(
            script("<!--x</script>y"),
            vec![text("<!--x"), end("script"), text("y")]
        );
        assert_eq!(
            script("<!---x</script>"),
            vec![text("<!---x"), end("script")]
        );
        assert_eq!(
            script("<!----x</script>"),
            vec![text("<!----x"), end("script")]
        );
        assert_eq!(
            script("<!-- a < b </script>"),
            vec![text("<!-- a < b "), end("script")]
        );
    }

    #[test]
    fn script_double_escaped_swallows_end_tag() {
        assert_eq!(
            script("<!--<script></script>-->x</script>"),
            vec![text("<!--<script></script>-->x"), end("script")]
        );
        assert_eq!(
            script("<!--<script </script>-->x"),
            vec![text("<!--<script </script>-->x")]
        );
        // Closing the inner script returns to the escaped state, where the end tag counts.
        assert_eq!(
            script("<!--<script>--></script>x"),
            vec![text("<!--<script>-->"), end("script"), text("x")]
        );
        assert_eq!(
            script("<!--<script>a-<b--</script>-x</script>y"),
            vec![
                text("<!--<script>a-<b--</script>-x"),
                end("script"),
                text("y")
            ]
        );
        // Not "script": the double-escape start does not trigger.
        assert_eq!(
            script("<!--<scripty></script>"),
            vec![text("<!--<scripty>"), end("script")]
        );
        assert_eq!(
            script("<!--<SCRIPT/>x</script>"),
            vec![text("<!--<SCRIPT/>x</script>")]
        );
    }

    #[test]
    fn script_dash_dash_gt_leaves_escape() {
        assert_eq!(
            script("<!--x--><!--y</script>"),
            vec![text("<!--x--><!--y"), end("script")]
        );
        assert_eq!(
            script("<!--x-->a<b</script>"),
            vec![text("<!--x-->a<b"), end("script")]
        );
        assert_eq!(
            script("<!--<script>x--></script></script>"),
            vec![text("<!--<script>x-->"), end("script"), end("script")]
        );
    }

    #[test]
    fn script_nul_and_eof() {
        assert_eq!(
            script("<!--\0-\0--\0<script>\0-\0--\0"),
            vec![text(
                "<!--\u{fffd}-\u{fffd}--\u{fffd}<script>\u{fffd}-\u{fffd}--\u{fffd}"
            )]
        );
        assert_eq!(script("<!--<script>"), vec![text("<!--<script>")]);
        assert_eq!(script("<!--"), vec![text("<!--")]);
        assert_eq!(script("<!-"), vec![text("<!-")]);
        assert_eq!(script("<"), vec![text("<")]);
    }

    #[test]
    fn named_reference_edge_cases() {
        assert_eq!(toks("&notit;"), vec![text("\u{ac}it;")]);
        assert_eq!(toks("&notin;"), vec![text("\u{2209}")]);
        assert_eq!(toks("&ampx"), vec![text("&x")]);
        assert_eq!(toks("&amp;"), vec![text("&")]);
        assert_eq!(toks("&NotEqualTilde;"), vec![text("\u{2242}\u{338}")]);
        assert_eq!(
            toks("&CounterClockwiseContourIntegral;"),
            vec![text("\u{2233}")]
        );
        assert_eq!(toks("&lang;&rang;"), vec![text("\u{27e8}\u{27e9}")]);
        assert_eq!(toks("&fjlig;"), vec![text("fj")]);
        assert_eq!(toks("&notit"), vec![text("\u{ac}it")]);
        assert_eq!(toks("&Notit;&zzz;&;&a"), vec![text("&Notit;&zzz;&;&a")]);
        assert_eq!(toks("&amp"), vec![text("&")]);
        // Very long runs stay linear and are left alone.
        let long = format!("&{}", "a".repeat(10_000));
        assert_eq!(toks(&long), vec![text(&long)]);
    }

    #[test]
    fn attribute_reference_exception_cases() {
        assert_eq!(
            toks("<a href=\"?a=1&copy=2\" b='&notit;' c=&copyx d=&copy e=\"&not\">"),
            vec![start(
                "a",
                &[
                    ("href", "?a=1&copy=2"),
                    ("b", "&notit;"),
                    ("c", "&copyx"),
                    ("d", "\u{a9}"),
                    ("e", "\u{ac}")
                ]
            )]
        );
    }

    #[test]
    fn bogus_comments() {
        assert_eq!(
            toks("<![CDATA[x]]>"),
            vec![Token::Comment("[CDATA[x]]".into())]
        );
        assert_eq!(toks("<!x"), vec![Token::Comment("x".into())]);
        assert_eq!(toks("</ x>"), vec![Token::Comment(" x".into())]);
        assert_eq!(toks("<!"), vec![Token::Comment(String::new())]);
    }

    fn pi(target: &str, data: &str) -> Token {
        Token::ProcessingInstruction {
            target: target.to_string(),
            data: data.to_string(),
        }
    }

    #[test]
    fn cdata_sections() {
        // In foreign content `<![CDATA[` starts a CDATA section.
        let mut t = Tokenizer::new("<![CDATA[x]]>y");
        t.set_foreign(true);
        assert_eq!(t.collect::<Vec<_>>(), vec![text("xy")]);
        // A lone `]` or `]]` before the end of the input is text.
        let mut t = Tokenizer::new("<![CDATA[a]]");
        t.set_foreign(true);
        assert_eq!(t.collect::<Vec<_>>(), vec![text("a]]")]);
        // A NULL stays a separate token: the tree construction stage turns it
        // into U+FFFD without setting the frameset-ok flag (section 13.2.6.5).
        let mut t = Tokenizer::new("<![CDATA[a\0b]]>");
        t.set_foreign(true);
        assert_eq!(
            t.collect::<Vec<_>>(),
            vec![text("a"), Token::Null, text("b")]
        );
    }

    #[test]
    fn cdata_is_a_bogus_comment_in_html_content() {
        assert_eq!(
            toks("<![CDATA[x]]>"),
            vec![Token::Comment("[CDATA[x]]".into())]
        );
    }

    #[test]
    fn null_is_a_character_token_only_in_foreign_content() {
        // In HTML content a NULL stays a character token (dropped later).
        assert_eq!(toks("a\0b"), vec![text("a\0b")]);
        let mut t = Tokenizer::new("a\0b");
        t.set_foreign(true);
        assert_eq!(
            t.collect::<Vec<_>>(),
            vec![text("a"), Token::Null, text("b")]
        );
    }

    #[test]
    fn processing_instructions() {
        assert_eq!(
            toks("<?t \0x='a\0b' long=\"1234567890\0\" ?\0?>"),
            vec![pi(
                "t",
                "\u{fffd}x='a\u{fffd}b' long=\"1234567890\u{fffd}\" ?\u{fffd}"
            )]
        );
        assert_eq!(toks("<?COMMENT?>"), vec![pi("COMMENT", "")]);
        assert_eq!(toks("<?COM--MENT?>"), vec![pi("COM--MENT", "")]);
        assert_eq!(toks("<?target data?>"), vec![pi("target", "data")]);
        assert_eq!(toks("<?_a-b1 x>"), vec![pi("_a-b1", "x")]);
        // Whitespace after the target is ignored, the rest of the data is not.
        assert_eq!(toks("<?a \t\n\x0c b ?>"), vec![pi("a", "b ")]);
        // A lone `>` closes the instruction; `?` is data unless `?>` follows.
        assert_eq!(toks("<?a?b>"), vec![pi("a", "?b")]);
        assert_eq!(toks("<?a??>"), vec![pi("a", "?")]);
        assert_eq!(toks("<?a???>"), vec![pi("a", "??")]);
        // EOF drops the unfinished instruction without a token.
        assert!(toks("<?a").is_empty());
        assert!(toks("<?a x").is_empty());
        assert!(toks("<?a x?").is_empty());
        assert!(toks("<?").is_empty());
        // xml and xml-stylesheet targets are bogus comments.
        assert_eq!(
            toks("<?xml version=\"1.0\">Hi"),
            vec![Token::Comment("?xml version=\"1.0\"".into()), text("Hi")]
        );
        assert_eq!(
            toks("<?XML-stylesheet a?>"),
            vec![Token::Comment("?XML-stylesheet a?".into())]
        );
        // An invalid first character or target becomes a bogus comment.
        assert_eq!(toks("<?#"), vec![Token::Comment("?#".into())]);
        assert_eq!(toks("<?a!b>"), vec![Token::Comment("?a!b".into())]);
        assert_eq!(toks("<?/>"), vec![Token::Comment("?/".into())]);
    }

    /// The scan in words must stop where a scan byte by byte does, at every length and place.
    #[test]
    fn run_to_finds_the_first_stop() {
        for len in 0..40 {
            for at in 0..=len {
                for stop in [b'<', b'&', 0] {
                    // Bytes a borrow can mismark: one above each stop, and high ones.
                    for fill in [b'a', 1, b'=', b'\'', 0x80, 0xbc, 0xff] {
                        let mut bytes = vec![fill; len];
                        for b in &mut bytes[at..] {
                            *b = stop;
                        }
                        assert_eq!(run_to(&bytes, [b'<', b'&', 0]), at);
                    }
                }
            }
        }
    }

    #[test]
    fn multi_byte_characters_next_to_state_changes() {
        assert_eq!(
            toks("é<Aé xÅ=漢 y='😀&amp;é' z=\"é&é\"w=ü>é&é;&amp;é</aé>é"),
            vec![
                text("é"),
                start(
                    "aé",
                    &[("xÅ", "漢"), ("y", "😀&é"), ("z", "é&é"), ("w", "ü")]
                ),
                text("é&é;&é"),
                end("aé"),
                text("é"),
            ]
        );
        assert_eq!(
            toks("<!--é-é--é-->é<!é>é<?é>é</é>é<é"),
            vec![
                Token::Comment("é-é--é".into()),
                text("é"),
                Token::Comment("é".into()),
                text("é"),
                Token::Comment("?é".into()),
                text("é"),
                Token::Comment("é".into()),
                text("é<é"),
            ]
        );
        assert_eq!(toks("<?pé d?>"), vec![Token::Comment("?pé d?".into())]);
        assert_eq!(toks("<?p é?é?>"), vec![pi("p", "é?é")]);
        assert_eq!(
            toks("<!DOCTYPE é PUBLIC 'é' \"漢\"é>"),
            vec![Token::Doctype {
                name: Some("é".into()),
                public_id: Some("é".into()),
                system_id: Some("漢".into()),
                force_quirks: false,
            }]
        );
        let mut t = Tokenizer::new("<![CDATA[é]é]]é]]>é");
        t.set_foreign(true);
        assert_eq!(t.collect::<Vec<_>>(), vec![text("é]é]]éé")]);
        assert_eq!(
            script("é<é</é</scripté<!--é-é<é<script>é</script>é-->é</script>é"),
            vec![
                text("é<é</é</scripté<!--é-é<é<script>é</script>é-->é"),
                end("script"),
                text("é"),
            ]
        );
    }

    #[test]
    fn cr_lf_at_every_border() {
        assert_eq!(
            toks("\r\n<a\r\nb\r=\r\n'\r\n'\r\n>\r<!--\r\n-->\r\n"),
            vec![
                text("\n"),
                start("a", &[("b", "\n")]),
                text("\n"),
                Token::Comment("\n".into()),
                text("\n"),
            ]
        );
        assert_eq!(
            script("\r\n</script\r\n>\r"),
            vec![text("\n"), end("script"), text("\n")]
        );
    }

    /// Byte offsets and positions count the source, whatever the newlines and characters.
    #[test]
    fn offsets_and_positions_count_the_source() {
        let input = "é\r\n漢\r<a>\r\n&#;😀";
        let mut t = Tokenizer::new(input);
        assert_eq!(t.next_token(), text("é\n漢\n"));
        assert_eq!(t.next_token(), start("a", &[]));
        assert_eq!(t.offset(), input.find("\r\n&").unwrap());
        assert_eq!(t.position(), (3, 4));
        assert_eq!(t.next_token(), text("\n&#;😀"));
        let errors = t.take_errors();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].offset, input.find('#').unwrap());
        assert_eq!(t.offset(), input.len());
        assert_eq!(t.position(), (4, 5));
    }

    #[test]
    fn written_text_has_no_place_in_the_source() {
        let input = "é<a>\r\nz&#;";
        let mut t = Tokenizer::new(input);
        assert_eq!(t.next_token(), text("é"));
        assert_eq!(t.next_token(), start("a", &[]));
        assert_eq!(t.position(), (1, 5));
        // A CR at the end of a write and the source's CR LF stay two newlines.
        t.insert("漢<b>\r");
        assert_eq!(t.next_token(), text("漢"));
        assert_eq!(t.next_token(), start("b", &[]));
        assert_eq!((t.offset(), t.position()), (5, (1, 5)));
        // A write inside written text, and an empty one.
        t.insert("😀\r\n&#;");
        t.insert("");
        assert_eq!(t.next_token(), text("😀\n&#;\n\nz&#;"));
        let offsets: Vec<usize> = t.take_errors().iter().map(|e| e.offset).collect();
        assert_eq!(offsets, vec![5, input.find('#').unwrap()]);
        assert_eq!((t.offset(), t.position()), (input.len(), (2, 5)));
    }

    /// A reference and an end tag cut in two by where a write ends go on into the source.
    #[test]
    fn written_text_joins_the_source() {
        let mut t = Tokenizer::new("p;é</sc");
        t.insert("&am");
        assert_eq!(t.next_token(), text("&é"));
        assert_eq!(t.next_token(), Token::Eof);
        let mut t = Tokenizer::new("ript>é");
        t.last_start_tag = "script".into();
        t.set_state(TextState::Script);
        t.insert("é</sc");
        assert_eq!(
            t.collect::<Vec<_>>(),
            vec![text("é"), end("script"), text("é")]
        );
    }
}
