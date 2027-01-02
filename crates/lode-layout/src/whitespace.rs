//! White-space processing (CSS Text 3 §4.1.1, phase I) for one inline
//! formatting context.
//!
//! - `normal` / `nowrap`: every run of collapsible white space (space, tab,
//!   line feed, carriage return, form feed: the HTML ASCII white space set)
//!   becomes one space, also across inline element boundaries. White space at
//!   the start of a paragraph (the context start or after a forced break) is
//!   removed here; white space at the end of a line is removed during line
//!   breaking.
//! - `pre`: spaces are preserved, a line feed forces a line break, a carriage
//!   return is dropped, and a tab stays a tab character in the text: inline layout gives it the
//!   width up to the next tab stop of `tab-size` (CSS Text 3 §4.2), which depends on where it
//!   falls on the line.
//! - `pre-wrap`: as `pre`, but soft wrapping is allowed after preserved spaces, and preserved
//!   spaces at the end of a line hang (they take no part in fitting or alignment; CSS Text 3
//!   §4.1.3). Hanging is unconditional here, also before a forced break.
//! - `break-spaces`: as `pre-wrap`, but the spaces do not hang, and a line may break after every
//!   preserved space (so a run of spaces can wrap in the middle).
//! - `pre-line`: spaces and tabs collapse like `normal`; a line feed forces a line break, and the
//!   collapsible spaces before it and after it are removed (§4.1.2).
//!
//! - An atomic inline (`inline-block`) becomes one U+FFFC OBJECT REPLACEMENT
//!   CHARACTER in its own run: it is not white space, so spaces on both sides
//!   of it are kept (each collapsed to one).
//!
//! `text-transform` is applied here, after white-space collapsing and before shaping, with the
//! full Unicode case mappings of `char::to_uppercase` / `to_lowercase` (so the text may change
//! length: `ß` becomes `SS`). `capitalize` uppercases the first letter or digit-bearing
//! character of each word, where a word starts at the paragraph start, after a white space
//! character or after an atomic inline, also across inline element boundaries; characters before
//! it that are neither letters nor digits (opening quotes, brackets) are skipped and left as is.
//! Deviations: the uppercase mapping is used where Unicode has a distinct titlecase (`ǆ` becomes
//! `Ǆ`, not `ǅ`), and a capital sigma is lowercased to `σ` even at the end of a word.
//!
//! `font-variant-caps: small-caps | all-small-caps` is synthesized here too (there is no OpenType
//! `smcp` / `c2sc` support): after `text-transform`, every lowercase letter (and, for
//! `all-small-caps`, every uppercase letter) is uppercased and its run is marked `small`, so inline
//! layout draws it at [`SMALL_CAPS_SCALE`] of the font size on the same baseline. Small and full
//! size characters of a word stay in one paragraph text, so there is no break opportunity between
//! them. Characters without case, and spaces, keep the full size.
//!
//! `::first-line` (see [`crate::first_line`]): text items and inline elements that have a
//! first-line style use it for everything before a source position ([`Styling::until`]); the
//! runs and marks of that part refer to the item by `items.len() + index` (see
//! [`Styling`]). The paragraph is ended at the position (a soft end, see
//! [`Paragraph::soft_end`]) so that the first line is a paragraph of its own. With
//! [`Styling::track`] each paragraph also records where its text came from ([`SrcRec`]), which
//! turns the end of the first line back into a source position.
//!
//! The output is a list of paragraphs (text between forced breaks), each one
//! string with runs mapping byte ranges back to their inline item.

use std::ops::Range;

use lode_css::{
    ComputedStyle, FontVariantCaps, Hyphens, LineBreak, OverflowWrap, TextTransform,
    TextTransformExtra, WhiteSpaceCollapse, WhiteSpaceTrim, WordBreak,
};
use lode_dom::{Document, NodeData};

use crate::box_gen::InlineItem;
use crate::text_transform::{full_size_kana, full_width, greek_upper, titlecase_special};

/// True for characters collapsed by `white-space: normal | nowrap`.
pub(crate) fn is_collapsible_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

/// The size of synthesized small capitals relative to the font size (CSS Fonts 4 §6.5 leaves the
/// factor to the UA; 0.7 is the usual synthesis).
pub(crate) const SMALL_CAPS_SCALE: f32 = 0.7;

/// How [`process_with`] applies first-line styles.
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct Styling {
    /// Everything before this source position `(item, byte offset in the item's text)` has its
    /// first-line style, where the item has one. `None`: no first-line styles. A text or
    /// element item styled that way is referred to as `items.len() + index` in [`Run::item`]
    /// and [`Mark::item`].
    pub until: Option<(usize, usize)>,
    /// Record [`Paragraph::src`].
    pub track: bool,
}

impl Styling {
    /// First-line styles for all items (the probe that finds the end of the first line).
    pub(crate) fn probe() -> Self {
        Styling {
            until: Some((usize::MAX, 0)),
            track: true,
        }
    }
    /// First-line styles up to `at`.
    pub(crate) fn until(at: (usize, usize)) -> Self {
        Styling {
            until: Some(at),
            track: false,
        }
    }
}

/// Where the text of a [`Paragraph`] came from: the source character `start..end` (bytes) of
/// item `item` ended at byte `out_end` of the paragraph text (collapsed white space and
/// removed characters have no text of their own, so `out_end` repeats). An atomic inline has
/// `start` 0 and `end` `usize::MAX`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SrcRec {
    pub out_end: usize,
    pub item: usize,
    pub start: usize,
    pub end: usize,
}

/// A run of processed text from one inline item.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Run {
    /// Byte range in [`Paragraph::text`].
    pub range: Range<usize>,
    /// Index of the originating item in the inline item list.
    pub item: usize,
    /// Soft wrapping allowed (`white-space: normal`).
    pub wrap: bool,
    /// Spaces are collapsible (and so removed at line end).
    pub collapsible: bool,
    /// Preserved spaces at the end of a line hang (`pre-wrap`, `preserve-spaces`).
    pub hang: bool,
    /// A line may break after every preserved space (`break-spaces`).
    pub break_spaces: bool,
    /// Synthesized small capitals: the run is drawn at [`SMALL_CAPS_SCALE`] of the item's size.
    pub small: bool,
    /// The run is the U+FFFC standing for an atomic inline item.
    pub atomic: bool,
    /// `word-break` of the run's style (`break-word` is folded into `overflow_wrap`).
    pub word_break: WordBreak,
    /// `overflow-wrap` of the run's style; `word-break: break-word` makes it `Anywhere`.
    pub overflow_wrap: OverflowWrap,
    /// `line-break` of the run's style (only `Anywhere` acts).
    pub line_break: LineBreak,
}

/// `(word-break, overflow-wrap)` as they act in layout: `word-break: break-word` behaves as
/// `normal` with `overflow-wrap: anywhere` (CSS Text 3 §5.2).
pub(crate) fn word_rules(
    word_break: WordBreak,
    overflow_wrap: OverflowWrap,
) -> (WordBreak, OverflowWrap) {
    if word_break == WordBreak::BreakWord {
        (WordBreak::Normal, OverflowWrap::Anywhere)
    } else {
        (word_break, overflow_wrap)
    }
}

/// An inline element boundary ([`InlineItem::Open`] / [`InlineItem::Close`]) at a byte offset of
/// [`Paragraph::text`]. Marks take no text; inline layout turns them into edge pieces.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mark {
    pub offset: usize,
    /// Index of the `Open` / `Close` item.
    pub item: usize,
    pub open: bool,
    /// Where a line break at `offset` puts the mark: `true` on the line before (the end edge of
    /// an element with content), `false` on the line after (a start edge, and both edges of an
    /// element without content).
    pub left: bool,
}

/// U+00AD SOFT HYPHEN, kept out of [`Paragraph::text`] (see [`Paragraph::shy`]).
pub(crate) const SOFT_HYPHEN: char = '\u{AD}';

/// The character standing for an atomic inline in a [`Paragraph`].
pub(crate) const OBJECT_REPLACEMENT: char = '\u{FFFC}';

/// Text between forced breaks.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Paragraph {
    pub text: String,
    pub runs: Vec<Run>,
    /// The paragraph ends with a forced break (so it produces a line even if empty).
    pub forced_end: bool,
    /// The floats that what comes after the forced break goes below.
    pub clear: lode_css::Clear,
    /// Inline element boundaries in tree order (offsets non-decreasing).
    pub marks: Vec<Mark>,
    /// Offsets in `text` of soft hyphens (U+00AD) that are soft wrap opportunities (`hyphens:
    /// manual`, wrapping text), increasing. U+00AD itself is never part of `text`.
    pub shy: Vec<usize>,
    /// Offsets in `text` just after a space that collapsed a wrapping space of another element
    /// into it, increasing: such a space keeps its soft wrap opportunity (CSS Text 3 §4.1.1).
    pub space_wraps: Vec<usize>,
    /// The paragraph ends where the first line of a block ends (see [`Styling`]) and not at a
    /// forced break: the line is a soft-wrapped one (`text-align`, not `text-align-last`).
    pub soft_end: bool,
    /// With [`Styling::track`]: the source of the text, by increasing `out_end`.
    pub src: Vec<SrcRec>,
}

impl Paragraph {
    /// The source position `(item, byte)` just after the text up to `offset` (a position at
    /// which everything before it is consumed). Needs [`Styling::track`].
    pub fn source_after(&self, offset: usize) -> Option<(usize, usize)> {
        let i = self.src.partition_point(|r| r.out_end <= offset);
        match i.checked_sub(1).and_then(|k| self.src.get(k)) {
            Some(r) if r.end == usize::MAX => Some((r.item + 1, 0)),
            Some(r) => Some((r.item, r.end)),
            None => self.src.first().map(|r| (r.item, r.start)),
        }
    }

    /// The marks belonging to the segment `start..end` (a segment between two cuts): those inside
    /// it, start edges at its start and end edges (`left`) at its end; everything at offset 0 goes
    /// with the first segment and everything at the paragraph end with the last.
    pub fn segment_marks(&self, start: usize, end: usize) -> impl Iterator<Item = &Mark> {
        let len = self.text.len();
        self.marks.iter().filter(move |m| {
            (m.offset > start && m.offset < end)
                || (m.offset == start && (start == 0 || !m.left))
                || (m.offset == end && (end == len || m.left))
        })
    }

    /// Whether a line break at `offset` is at a soft hyphen, i.e. shows a hyphen. A soft hyphen
    /// next to white space or to a hyphen character is not a hyphenation point.
    pub fn is_shy_cut(&self, offset: usize) -> bool {
        if self.shy.binary_search(&offset).is_err() {
            return false;
        }
        let before = self.text.get(..offset).and_then(|t| t.chars().next_back());
        let after = self.text.get(offset..).and_then(|t| t.chars().next());
        matches!((before, after), (Some(b), Some(a))
            if !b.is_whitespace() && !a.is_whitespace() && !matches!(b, '-' | '\u{2010}'))
    }

    /// Whether the paragraph ends at a soft hyphen that shows a hyphen (the end of a first line
    /// that was cut there, see [`Paragraph::soft_end`]).
    pub fn ends_at_shy(&self) -> bool {
        let len = self.text.len();
        self.shy.binary_search(&len).is_ok()
            && self
                .text
                .chars()
                .next_back()
                .is_some_and(|b| !b.is_whitespace() && !matches!(b, '-' | '\u{2010}'))
    }

    /// Where the trailing spaces of the segment `start..end` begin: the spaces that hang at the
    /// end of a line (collapsible ones, removed there, and preserved ones of `pre-wrap`, kept
    /// but excluded from fitting and alignment). `end` when there are none.
    pub fn hang_start(&self, start: usize, end: usize) -> usize {
        let mut at = end;
        while at > start {
            let Some(c) = self.text[..at].chars().next_back() else {
                break;
            };
            // Anything but a space character ends the sequence whatever its run.
            if !matches!(c, ' ' | '\t') && !is_other_space_separator(c) {
                break;
            }
            let Some(run) = self.run_at(at - c.len_utf8()) else {
                break;
            };
            let hangs = match c {
                ' ' | '\t' => run.collapsible || run.hang,
                // Other space separators hang too, whatever the collapsing (CSS Text 3 §4.1.3),
                // in wrapping text that is not `break-spaces`.
                c if is_other_space_separator(c) => run.wrap && !run.break_spaces && !run.atomic,
                _ => false,
            };
            if !hangs || at - c.len_utf8() < start {
                break;
            }
            at -= c.len_utf8();
        }
        at
    }

    /// Whether the trailing sequence `range` (from [`Paragraph::hang_start`]) holds an other
    /// space separator: such a sequence is preserved (never removed), only hanging.
    pub fn has_space_separator(&self, range: Range<usize>) -> bool {
        self.text
            .get(range)
            .is_some_and(|t| t.chars().any(is_other_space_separator))
    }

    /// The run containing byte `offset`, if any.
    pub fn run_at(&self, offset: usize) -> Option<&Run> {
        let i = self.runs.partition_point(|r| r.range.end <= offset);
        self.runs.get(i).filter(|r| r.range.contains(&offset))
    }
}

/// The space separators (general category Zs) other than the space and the no-break space:
/// U+1680, U+2000..U+200A, U+202F, U+205F, U+3000. They hang at the end of a line like
/// preserved spaces (CSS Text 3 §4.1.3) but are never removed.
pub(crate) fn is_other_space_separator(c: char) -> bool {
    matches!(
        c,
        '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    )
}

/// The `text-transform` of the text being pushed.
#[derive(Copy, Clone)]
struct Transform {
    case: TextTransform,
    extra: TextTransformExtra,
    /// The text is Greek (`uppercase` removes the tonos).
    greek: bool,
}

/// Whether the nearest `lang` attribute at or above `node` names Greek (`el`, `el-GR`, ...).
pub(crate) fn lang_is_greek(doc: &Document, node: lode_dom::NodeId) -> bool {
    let mut at = Some(node);
    while let Some(id) = at {
        if let Some(lang) = doc.element(id).and_then(|e| e.attr("lang")) {
            let lang = lang.trim();
            return lang.len() >= 2
                && lang.is_char_boundary(2)
                && lang[..2].eq_ignore_ascii_case("el")
                && matches!(lang.as_bytes().get(2), None | Some(b'-' | b'_'));
        }
        at = doc.flat_parent(id);
    }
    false
}

struct Builder {
    paragraphs: Vec<Paragraph>,
    current: Paragraph,
    /// The previous character was a collapsible space (or we are at a paragraph start).
    prev_space: bool,
    /// The next non-white-space character starts a word (for `text-transform: capitalize`).
    word_start: bool,
    /// Indices into `current.marks` of the `Open` marks without a `Close` yet in this paragraph.
    open_marks: Vec<usize>,
    /// The `Run::hang` / `Run::break_spaces` of the characters being pushed.
    hang: bool,
    break_spaces: bool,
    /// The `Run::word_break` / `Run::overflow_wrap` of the characters being pushed.
    word_break: WordBreak,
    overflow_wrap: OverflowWrap,
    line_break: LineBreak,
    /// `hyphens` of the text being pushed.
    hyphens: Hyphens,
    /// `font-variant-caps` of the text being pushed.
    caps: FontVariantCaps,
    /// The number of items (the offset of the item indices of first-line styled items).
    n: usize,
    /// First-line styles are still in effect, and where they end (see [`Styling`]).
    fl_active: bool,
    until: Option<(usize, usize)>,
    track: bool,
    /// The first line ends before the next thing that is pushed (unless that is a forced break,
    /// which ends the paragraph anyway).
    split_pending: bool,
    /// Source byte ranges discarded by `white-space-trim`, by item (empty when none).
    skip: Vec<Vec<(usize, usize)>>,
}

impl Builder {
    /// Pushes `c` after applying `transform`; may push several characters.
    fn push_text(&mut self, c: char, item: usize, wrap: bool, collapsible: bool, t: Transform) {
        let at = (item, wrap, collapsible);
        if c.is_whitespace() {
            self.word_start = true;
            return self.push_mapped(c, at, t.extra);
        }
        match t.case {
            TextTransform::None => self.push_mapped(c, at, t.extra),
            TextTransform::Uppercase => self.push_upper(c, at, t),
            TextTransform::Lowercase => {
                for l in c.to_lowercase() {
                    self.push_mapped(l, at, t.extra);
                }
            }
            TextTransform::Capitalize => {
                if self.word_start && c.is_alphanumeric() {
                    match titlecase_special(c) {
                        Some(title) => {
                            for u in title.chars() {
                                self.push_mapped(u, at, t.extra);
                            }
                        }
                        None => self.push_upper(c, at, t),
                    }
                } else {
                    self.push_mapped(c, at, t.extra);
                }
            }
        }
        if c.is_alphanumeric() {
            self.word_start = false;
        }
    }

    /// Pushes the uppercase mapping of `c` (without the tonos in Greek text).
    fn push_upper(&mut self, c: char, at: (usize, bool, bool), t: Transform) {
        if t.greek
            && t.case == TextTransform::Uppercase
            && let Some(u) = greek_upper(c)
        {
            return self.push_mapped(u, at, t.extra);
        }
        for u in c.to_uppercase() {
            self.push_mapped(u, at, t.extra);
        }
    }

    /// Pushes `c` after the `full-size-kana` and `full-width` mappings (in that order).
    fn push_mapped(&mut self, c: char, at: (usize, bool, bool), extra: TextTransformExtra) {
        let mut c = c;
        if extra.full_size_kana {
            c = full_size_kana(c);
        }
        if extra.full_width {
            c = full_width(c);
        }
        self.push_char(c, at.0, at.1, at.2);
    }

    /// Pushes `c`, synthesizing small capitals when `font-variant-caps` asks for them.
    fn push_char(&mut self, c: char, item: usize, wrap: bool, collapsible: bool) {
        let small = match self.caps {
            FontVariantCaps::Normal | FontVariantCaps::Unicase | FontVariantCaps::TitlingCaps => {
                false
            }
            FontVariantCaps::PetiteCaps | FontVariantCaps::SmallCaps => c.is_lowercase(),
            FontVariantCaps::AllPetiteCaps | FontVariantCaps::AllSmallCaps => {
                c.is_lowercase() || c.is_uppercase()
            }
        };
        if small {
            for u in c.to_uppercase() {
                self.push_raw(u, item, wrap, collapsible, true);
            }
        } else {
            self.push_raw(c, item, wrap, collapsible, false);
        }
    }

    /// Ends the paragraph at a pending end of the first line.
    fn flush_split(&mut self) {
        if !self.split_pending {
            return;
        }
        self.split_pending = false;
        let mut p = std::mem::take(&mut self.current);
        p.forced_end = true;
        p.soft_end = true;
        self.paragraphs.push(p);
        self.open_marks.clear();
        self.prev_space = true;
        self.word_start = true;
    }

    /// Notes that the source position `(item, byte)` is reached: the first-line styles end
    /// there when that is the end position.
    fn reach(&mut self, item: usize, byte: usize) {
        let Some((i, b)) = self.until else { return };
        if self.fl_active && (item > i || (item == i && byte >= b)) {
            self.fl_active = false;
            let p = &self.current;
            if !(p.text.is_empty() && p.marks.is_empty() && p.runs.is_empty()) {
                self.split_pending = true;
            }
            // The text after the end is at the start of a paragraph: its leading white space
            // collapses away, and a word starts there.
            self.prev_space = true;
            self.word_start = true;
        }
    }

    /// Records the source character `start..end` of `item` as consumed (see [`SrcRec`]).
    fn note(&mut self, item: usize, start: usize, end: usize) {
        if self.track {
            let out_end = self.current.text.len();
            self.current.src.push(SrcRec {
                out_end,
                item,
                start,
                end,
            });
        }
    }

    fn push_raw(&mut self, c: char, item: usize, wrap: bool, collapsible: bool, small: bool) {
        self.flush_split();
        let p = &mut self.current;
        if c == SOFT_HYPHEN {
            // Never part of the text: a wrap opportunity under `hyphens: manual`, else dropped.
            let at = p.text.len();
            if wrap && self.hyphens != Hyphens::None && at > 0 && p.shy.last() != Some(&at) {
                p.shy.push(at);
            }
            return;
        }
        let start = p.text.len();
        p.text.push(c);
        self.extend_run(start, item, wrap, collapsible, small);
    }

    /// Pushes `s`, printable ASCII only, as [`Builder::push_text`] would push its characters one
    /// by one without a text transform or synthesized capitals.
    fn push_ascii(&mut self, s: &str, item: usize, wrap: bool, collapsible: bool) {
        debug_assert!(s.bytes().all(|b| b.is_ascii_graphic()));
        self.flush_split();
        let start = self.current.text.len();
        self.current.text.push_str(s);
        self.extend_run(start, item, wrap, collapsible, false);
        if s.bytes().any(|b| b.is_ascii_alphanumeric()) {
            self.word_start = false;
        }
    }

    /// Makes the text from byte `start` to the end of the paragraph part of the last run when it
    /// continues it, else of a new run.
    fn extend_run(
        &mut self,
        start: usize,
        item: usize,
        wrap: bool,
        collapsible: bool,
        small: bool,
    ) {
        let p = &mut self.current;
        let end = p.text.len();
        match p.runs.last_mut() {
            Some(r) if r.item == item && r.small == small && r.range.end == start => {
                r.range.end = end
            }
            _ => p.runs.push(Run {
                range: start..end,
                item,
                wrap,
                collapsible,
                small,
                hang: self.hang,
                break_spaces: self.break_spaces,
                atomic: false,
                word_break: self.word_break,
                overflow_wrap: self.overflow_wrap,
                line_break: self.line_break,
            }),
        }
    }

    fn mark(&mut self, item: usize, open: bool) {
        self.flush_split();
        let offset = self.current.text.len();
        let mark = |left: bool| Mark {
            offset,
            item,
            open,
            left,
        };
        if open {
            self.open_marks.push(self.current.marks.len());
            self.current.marks.push(mark(false));
            return;
        }
        match self.open_marks.pop() {
            // An element without content: both edges stay together.
            Some(i) if self.current.marks[i].offset == offset => {
                self.current.marks.push(mark(false));
            }
            Some(_) => self.current.marks.push(mark(true)),
            None => {
                // The element opened in an earlier paragraph: it ends where that one ended, not
                // on the line after the forced break.
                let at_start = self.current.text.is_empty() && self.current.marks.is_empty();
                match self.paragraphs.last_mut() {
                    Some(prev) if at_start => {
                        let m = Mark {
                            offset: prev.text.len(),
                            ..mark(true)
                        };
                        prev.marks.push(m);
                    }
                    _ => self.current.marks.push(mark(true)),
                }
            }
        }
    }

    /// Removes the collapsible space at the end of the paragraph, if any (`pre-line`: spaces
    /// before a preserved line feed), keeping runs and marks consistent.
    /// A wrapping space of `item` was collapsed into the space before it.
    fn keep_space_wrap(&mut self, item: usize) {
        let p = &mut self.current;
        let at = p.text.len();
        if p.runs.last().is_some_and(|r| r.item != item && !r.wrap)
            && p.text.ends_with(' ')
            && p.space_wraps.last() != Some(&at)
        {
            p.space_wraps.push(at);
        }
    }

    fn trim_collapsible_space(&mut self) {
        let p = &mut self.current;
        let Some(run) = p.runs.last_mut() else { return };
        if !run.collapsible || run.atomic || !p.text.ends_with(' ') {
            return;
        }
        let new_len = p.text.len() - 1;
        p.text.truncate(new_len);
        run.range.end = new_len;
        if run.range.is_empty() {
            p.runs.pop();
        }
        for m in &mut p.marks {
            m.offset = m.offset.min(new_len);
        }
    }

    fn forced_break(&mut self, clear: lode_css::Clear) {
        self.split_pending = false;
        let mut p = std::mem::take(&mut self.current);
        p.forced_end = true;
        p.clear = clear;
        self.paragraphs.push(p);
        self.open_marks.clear();
        self.prev_space = true;
        self.word_start = true;
    }
}

impl Builder {
    /// Processes `text`, the part from byte `base` of the text of item `real`, with `style`; the
    /// runs and marks refer to the item as `eff` (see [`Styling`]).
    fn text_run(
        &mut self,
        text: &str,
        base: usize,
        real: usize,
        eff: usize,
        style: &ComputedStyle,
        greek: bool,
    ) {
        let t = Transform {
            case: style.text_transform,
            extra: style.text_transform_extra,
            greek,
        };
        let ws = style.white_space_collapse;
        // Preserved spaces hang at the end of a wrapping line (`pre-wrap`).
        self.hang = matches!(
            ws,
            WhiteSpaceCollapse::Preserve | WhiteSpaceCollapse::PreserveSpaces
        ) && style.wraps();
        self.break_spaces = ws == WhiteSpaceCollapse::BreakSpaces;
        (self.word_break, self.overflow_wrap) = word_rules(style.word_break, style.overflow_wrap);
        self.line_break = style.line_break;
        self.hyphens = style.hyphens;
        // Native features need the original text.
        self.caps = if style.font_synthesis_small_caps && style.native_caps.is_none() {
            style.font_variant_caps
        } else {
            FontVariantCaps::Normal
        };
        match ws {
            WhiteSpaceCollapse::Collapse | WhiteSpaceCollapse::PreserveBreaks => {
                let wrap = style.wraps();
                // Without a transform, synthesized capitals or source tracking, a stretch of
                // printable ASCII (no white space, no soft hyphen) is pushed at once.
                let plain = t.case == TextTransform::None
                    && !t.extra.full_width
                    && !t.extra.full_size_kana
                    && self.caps == FontVariantCaps::Normal
                    && !self.track;
                let ranges = self.skip.get(real).cloned().unwrap_or_default();
                let mut si = ranges.partition_point(|r| r.1 <= base);
                let mut bi = 0;
                while let Some(c) = text.get(bi..).and_then(|r| r.chars().next()) {
                    if plain && c.is_ascii_graphic() {
                        let len = text.as_bytes()[bi..]
                            .iter()
                            .take_while(|b| b.is_ascii_graphic())
                            .count();
                        self.push_ascii(&text[bi..bi + len], eff, wrap, true);
                        self.prev_space = false;
                        bi += len;
                        continue;
                    }
                    let (from, to) = (base + bi, base + bi + c.len_utf8());
                    bi += c.len_utf8();
                    while si < ranges.len() && ranges[si].1 <= from {
                        si += 1;
                    }
                    if ranges.get(si).is_some_and(|&(s, e)| from >= s && to <= e) {
                        self.note(real, from, to);
                        continue;
                    }
                    if c == '\n' && ws == WhiteSpaceCollapse::PreserveBreaks {
                        self.trim_collapsible_space();
                        self.forced_break(lode_css::Clear::None);
                        continue;
                    } else if is_collapsible_ws(c) {
                        if !self.prev_space {
                            self.push_text(' ', eff, wrap, true, t);
                            self.prev_space = true;
                        } else if wrap {
                            self.keep_space_wrap(eff);
                        }
                    } else if c == SOFT_HYPHEN {
                        self.push_text(c, eff, wrap, true, t);
                    } else {
                        self.push_text(c, eff, wrap, true, t);
                        self.prev_space = false;
                    }
                    self.note(real, from, to);
                }
            }
            WhiteSpaceCollapse::Preserve
            | WhiteSpaceCollapse::PreserveSpaces
            | WhiteSpaceCollapse::BreakSpaces => {
                let wrap = style.wraps();
                let ranges = self.skip.get(real).cloned().unwrap_or_default();
                let mut si = ranges.partition_point(|r| r.1 <= base);
                for (bi, c) in text.char_indices() {
                    let (from, to) = (base + bi, base + bi + c.len_utf8());
                    while si < ranges.len() && ranges[si].1 <= from {
                        si += 1;
                    }
                    if ranges.get(si).is_some_and(|&(s, e)| from >= s && to <= e) {
                        self.note(real, from, to);
                        continue;
                    }
                    match c {
                        // `preserve-spaces`: a segment break is a preserved space.
                        '\n' if ws == WhiteSpaceCollapse::PreserveSpaces => {
                            self.push_text(' ', eff, wrap, false, t);
                            self.prev_space = false;
                        }
                        '\n' => {
                            self.forced_break(lode_css::Clear::None);
                            continue;
                        }
                        '\r' => {}
                        SOFT_HYPHEN => self.push_text(c, eff, wrap, false, t),
                        c => {
                            self.push_text(c, eff, wrap, false, t);
                            self.prev_space = false;
                        }
                    }
                    self.note(real, from, to);
                }
            }
        }
    }
}

/// An open inline element whose `white-space-trim` is not `none`.
struct TrimFrame {
    inner: bool,
    discard_after: bool,
    open_pos: usize,
    /// No non-white-space character has been seen inside the element yet.
    leading: bool,
}

fn flush_skip(start: &mut Option<usize>, end: usize, out: &mut Vec<(usize, usize)>) {
    if let Some(a) = start.take()
        && a < end
    {
        out.push((a, end));
    }
}

#[allow(clippy::too_many_arguments)]
fn trim_block_content(
    seen: &mut bool,
    leading_break: &mut Option<usize>,
    trailing_break: &mut Option<usize>,
    out: &mut Vec<(usize, usize)>,
) {
    if !*seen {
        *seen = true;
        if let Some(end) = leading_break.take()
            && end > 0
        {
            out.push((0, end));
        }
    }
    *trailing_break = None;
}

/// The source byte ranges discarded by `white-space-trim` (CSS Text 4 §4.2), by item.
/// `white-space-trim` is applied before Phase I collapsing (the spec): the ranges are found
/// on the source text and characters in them are skipped as if they were not there.
fn trim_plan(
    items: &[InlineItem],
    doc: &Document,
    block_trim: WhiteSpaceTrim,
) -> Vec<Vec<(usize, usize)>> {
    if block_trim.is_none()
        && !items.iter().any(|i| match i {
            InlineItem::Open(o) => o.abs.is_none() && !o.style.white_space_trim.is_none(),
            InlineItem::Atomic(a) => {
                a.node.style.display == lode_css::Display::InlineBlock
                    && a.node.replaced().is_none()
                    && !a.node.style.white_space_trim.is_none()
            }
            _ => false,
        })
    {
        return Vec::new();
    }
    let mut out: Vec<(usize, usize)> = Vec::new();
    // Open elements, in order (markers in the source have no trim).
    let mut frames: Vec<Option<TrimFrame>> = Vec::new();
    // Indices into `frames` of elements with `discard-inner` still discarding their start.
    let mut leading: Vec<usize> = Vec::new();
    let mut pending_after = false;
    let mut last_non_ws_end = 0usize;
    let mut in_tail = false;
    let mut tail_start = 0usize;
    let mut skip_start: Option<usize> = None;
    let mut pos = 0usize;
    // Block container `discard-inner`.
    let mut block_seen = false;
    let mut block_leading_break: Option<usize> = None;
    let mut block_any_break = false;
    let mut block_trailing_break: Option<usize> = None;
    let mut segments: Vec<(usize, usize, usize)> = Vec::new();
    let clear_leading = |frames: &mut [Option<TrimFrame>], leading: &mut Vec<usize>| {
        for i in leading.drain(..) {
            if let Some(Some(f)) = frames.get_mut(i) {
                f.leading = false;
            }
        }
    };
    for (index, item) in items.iter().enumerate() {
        match item {
            InlineItem::Text {
                node,
                style,
                generated,
                ..
            } => {
                let text: &str = match (generated, doc.data(*node)) {
                    (Some(g), _) => g,
                    (None, NodeData::Text(t)) => t,
                    _ => continue,
                };
                let base = pos;
                let ws = style.white_space_collapse;
                for (bi, c) in text.char_indices() {
                    let a = base + bi;
                    let b = a + c.len_utf8();
                    let is_ws = is_collapsible_ws(c);
                    let is_break = c == '\n';
                    let collapsible = is_ws
                        && match ws {
                            WhiteSpaceCollapse::Collapse => true,
                            WhiteSpaceCollapse::PreserveBreaks => !is_break,
                            _ => false,
                        };
                    if is_ws {
                        let skip = !leading.is_empty() || (pending_after && collapsible);
                        if skip {
                            if skip_start.is_none() {
                                skip_start = Some(a);
                            }
                        } else {
                            flush_skip(&mut skip_start, a, &mut out);
                        }
                        if !collapsible {
                            pending_after = false;
                        }
                        if collapsible {
                            if !in_tail {
                                tail_start = a;
                                in_tail = true;
                            }
                        } else {
                            in_tail = false;
                        }
                        if block_trim.discard_inner {
                            if !block_seen {
                                if is_break {
                                    block_leading_break = Some(b);
                                }
                            } else if is_break && block_trailing_break.is_none() {
                                block_trailing_break = Some(a);
                            }
                            if is_break {
                                block_any_break = true;
                            }
                        }
                    } else {
                        flush_skip(&mut skip_start, a, &mut out);
                        for i in leading.drain(..) {
                            if let Some(Some(f)) = frames.get_mut(i) {
                                f.leading = false;
                            }
                        }
                        pending_after = false;
                        last_non_ws_end = b;
                        in_tail = false;
                        if block_trim.discard_inner {
                            trim_block_content(
                                &mut block_seen,
                                &mut block_leading_break,
                                &mut block_trailing_break,
                                &mut out,
                            );
                        }
                    }
                }
                pos = base + text.len();
                if !text.is_empty() {
                    segments.push((base, pos, index));
                }
            }
            InlineItem::Atomic(a) => {
                // An inline-block that is a block container (not replaced, not a flex,
                // grid or table wrapper) takes `discard-before` and `discard-after` at
                // its outer edges (CSS Text 4 §4.2).
                let trim = if a.node.style.display == lode_css::Display::InlineBlock
                    && a.node.replaced().is_none()
                {
                    a.node.style.white_space_trim
                } else {
                    WhiteSpaceTrim::NONE
                };
                if trim.discard_before && in_tail && tail_start < pos {
                    out.push((tail_start, pos));
                }
                flush_skip(&mut skip_start, pos, &mut out);
                clear_leading(&mut frames, &mut leading);
                pending_after = trim.discard_after;
                last_non_ws_end = pos;
                in_tail = false;
                if block_trim.discard_inner {
                    trim_block_content(
                        &mut block_seen,
                        &mut block_leading_break,
                        &mut block_trailing_break,
                        &mut out,
                    );
                }
            }
            InlineItem::LineBreak(_) => {
                flush_skip(&mut skip_start, pos, &mut out);
                clear_leading(&mut frames, &mut leading);
                pending_after = false;
                last_non_ws_end = pos;
                in_tail = false;
                if block_trim.discard_inner {
                    trim_block_content(
                        &mut block_seen,
                        &mut block_leading_break,
                        &mut block_trailing_break,
                        &mut out,
                    );
                }
            }
            InlineItem::Open(o) => {
                if o.abs.is_some() {
                    // A marker for an out-of-flow box is content at this position.
                    flush_skip(&mut skip_start, pos, &mut out);
                    clear_leading(&mut frames, &mut leading);
                    pending_after = false;
                    last_non_ws_end = pos;
                    in_tail = false;
                    if block_trim.discard_inner {
                        trim_block_content(
                            &mut block_seen,
                            &mut block_leading_break,
                            &mut block_trailing_break,
                            &mut out,
                        );
                    }
                    frames.push(None);
                    continue;
                }
                let trim = o.style.white_space_trim;
                if trim.discard_before && in_tail && tail_start < pos {
                    out.push((tail_start, pos));
                }
                if trim.discard_inner {
                    frames.push(Some(TrimFrame {
                        inner: true,
                        discard_after: trim.discard_after,
                        open_pos: pos,
                        leading: true,
                    }));
                    leading.push(frames.len() - 1);
                } else if trim.discard_after {
                    frames.push(Some(TrimFrame {
                        inner: false,
                        discard_after: true,
                        open_pos: pos,
                        leading: false,
                    }));
                } else {
                    frames.push(None);
                }
            }
            InlineItem::Close => {
                let index = frames.len().saturating_sub(1);
                let Some(Some(f)) = frames.pop() else {
                    continue;
                };
                if f.inner {
                    if f.leading {
                        if leading.last() == Some(&index) {
                            leading.pop();
                        } else if let Some(i) = leading.iter().position(|&i| i == index) {
                            leading.remove(i);
                        }
                        if f.open_pos < pos {
                            out.push((f.open_pos, pos));
                        }
                    } else if last_non_ws_end < pos {
                        out.push((last_non_ws_end, pos));
                    }
                }
                if f.discard_after {
                    pending_after = true;
                }
            }
        }
    }
    flush_skip(&mut skip_start, pos, &mut out);
    if block_trim.discard_inner {
        if !block_seen {
            if block_any_break && pos > 0 {
                out.push((0, pos));
            }
        } else if let Some(start) = block_trailing_break
            && start < pos
        {
            out.push((start, pos));
        }
    }
    out.retain(|&(a, b)| a < b);
    out.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (a, b) in out {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    let mut skip: Vec<Vec<(usize, usize)>> = vec![Vec::new(); items.len()];
    let mut k = 0;
    for (base, end, item) in segments {
        while k < merged.len() && merged[k].1 <= base {
            k += 1;
        }
        let mut j = k;
        while j < merged.len() && merged[j].0 < end {
            let a = merged[j].0.max(base);
            let b = merged[j].1.min(end);
            if a < b {
                skip[item].push((a - base, b - base));
            }
            if merged[j].1 <= end {
                j += 1;
            } else {
                break;
            }
        }
        k = j;
    }
    skip
}

/// Applies white-space processing to the items of one inline formatting context.
pub(crate) fn process(items: &[InlineItem], doc: &Document) -> Vec<Paragraph> {
    process_with_trim(items, doc, Styling::default(), WhiteSpaceTrim::NONE)
}

/// [`process`] with first-line styles (see [`Styling`]).
#[cfg(test)]
pub(crate) fn process_with(
    items: &[InlineItem],
    doc: &Document,
    styling: Styling,
) -> Vec<Paragraph> {
    process_with_trim(items, doc, styling, WhiteSpaceTrim::NONE)
}

/// [`process_with`] for the content of a block container with `white-space-trim` `block_trim`.
pub(crate) fn process_with_trim(
    items: &[InlineItem],
    doc: &Document,
    styling: Styling,
    block_trim: WhiteSpaceTrim,
) -> Vec<Paragraph> {
    let _t = crate::timing::scope(crate::timing::Stage::Whitespace);
    let skip = trim_plan(items, doc, block_trim);
    let mut b = Builder {
        paragraphs: Vec::new(),
        current: Paragraph::default(),
        prev_space: true,
        word_start: true,
        open_marks: Vec::new(),
        hang: false,
        break_spaces: false,
        word_break: WordBreak::Normal,
        overflow_wrap: OverflowWrap::Normal,
        line_break: LineBreak::Auto,
        hyphens: Hyphens::Manual,
        caps: FontVariantCaps::Normal,
        n: items.len(),
        fl_active: styling.until.is_some(),
        until: styling.until,
        track: styling.track,
        split_pending: false,
        skip,
    };
    for (index, item) in items.iter().enumerate() {
        b.reach(index, 0);
        match item {
            InlineItem::LineBreak(clear) => b.forced_break(*clear),
            InlineItem::Open(o) => {
                let eff = if b.fl_active && o.first_line.is_some() {
                    b.n + index
                } else {
                    index
                };
                b.mark(eff, true);
            }
            InlineItem::Close => b.mark(index, false),
            InlineItem::Atomic(a) => {
                b.hang = false;
                b.break_spaces = false;
                b.word_break = WordBreak::Normal;
                b.overflow_wrap = OverflowWrap::Normal;
                b.line_break = LineBreak::Auto;
                b.caps = FontVariantCaps::Normal;
                b.push_char(OBJECT_REPLACEMENT, index, a.wrap, false);
                if let Some(r) = b.current.runs.last_mut() {
                    r.atomic = true;
                }
                b.note(index, 0, usize::MAX);
                b.prev_space = false;
                b.word_start = true;
            }
            InlineItem::Text {
                node,
                style,
                generated,
                first_line,
                ..
            } => {
                let text: &str = match (generated, doc.data(*node)) {
                    (Some(g), _) => g,
                    (None, NodeData::Text(t)) => t,
                    _ => continue,
                };
                // Upper-casing Greek text drops the tonos (the language is the `lang` of the
                // nearest ancestor that has one).
                let greek =
                    style.text_transform == TextTransform::Uppercase && lang_is_greek(doc, *node);
                // The place to break of a `<wbr>` does not keep the spaces around it apart.
                let after_space = b.prev_space
                    && generated.as_deref() == Some("\u{200B}")
                    && doc.element(*node).is_some_and(|e| e.name == "wbr");
                let mut base = 0;
                loop {
                    let mut end = text.len();
                    if b.fl_active
                        && let Some((i, at)) = b.until
                        && i == index
                        && at > base
                        && at < end
                    {
                        end = at;
                        while !text.is_char_boundary(end) {
                            end += 1;
                        }
                    }
                    let (st, eff) = match (b.fl_active, first_line) {
                        (true, Some(f)) => (&**f, b.n + index),
                        _ => (&**style, index),
                    };
                    b.text_run(&text[base..end], base, index, eff, st, greek);
                    if end >= text.len() {
                        break;
                    }
                    base = end;
                    b.reach(index, base);
                }
                b.prev_space |= after_space;
            }
        }
    }
    let last = std::mem::take(&mut b.current);
    if !last.text.is_empty() || !last.marks.is_empty() {
        b.paragraphs.push(last);
    }
    b.paragraphs
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_css::{ComputedStyle, WhiteSpace};

    fn items(doc: &mut Document, parts: &[(&str, WhiteSpace)]) -> Vec<InlineItem> {
        parts
            .iter()
            .map(|(t, ws)| {
                if *t == "<br>" {
                    InlineItem::LineBreak(lode_css::Clear::None)
                } else {
                    let node = doc.create_text(*t);
                    let style = ComputedStyle {
                        white_space_collapse: ws.collapse(),
                        text_wrap_mode: if ws.wraps() {
                            lode_css::TextWrapMode::Wrap
                        } else {
                            lode_css::TextWrapMode::Nowrap
                        },
                        ..ComputedStyle::default()
                    };
                    InlineItem::Text {
                        node,
                        style: lode_css::SharedStyle::new(style),
                        generated: None,
                        first_line: None,
                        option_selected: false,
                        marker: false,
                    }
                }
            })
            .collect()
    }

    fn texts(ps: &[Paragraph]) -> Vec<&str> {
        ps.iter().map(|p| p.text.as_ref()).collect()
    }

    #[test]
    fn collapses_across_items() {
        let mut d = Document::new();
        let it = items(
            &mut d,
            &[
                ("  Hello \n\t ", WhiteSpace::Normal),
                ("  big ", WhiteSpace::Normal),
                ("world ", WhiteSpace::Normal),
            ],
        );
        let ps = process(&it, &d);
        assert_eq!(texts(&ps), ["Hello big world "]);
        assert_eq!(ps[0].runs.len(), 3);
        assert_eq!(ps[0].runs[0].range, 0..6);
        assert_eq!(ps[0].runs[1].range, 6..10);
        assert!(!ps[0].forced_end);
    }

    #[test]
    fn whitespace_only_item_between_words() {
        let mut d = Document::new();
        let it = items(
            &mut d,
            &[
                ("a", WhiteSpace::Normal),
                ("   ", WhiteSpace::Normal),
                ("b", WhiteSpace::Normal),
            ],
        );
        assert_eq!(texts(&process(&it, &d)), ["a b"]);
    }

    #[test]
    fn br_splits_and_drops_leading_space() {
        let mut d = Document::new();
        let it = items(
            &mut d,
            &[
                ("one ", WhiteSpace::Normal),
                ("<br>", WhiteSpace::Normal),
                (" two", WhiteSpace::Normal),
            ],
        );
        let ps = process(&it, &d);
        assert_eq!(texts(&ps), ["one ", "two"]);
        assert!(ps[0].forced_end && !ps[1].forced_end);
    }

    #[test]
    fn pre_preserves_and_breaks() {
        let mut d = Document::new();
        let it = items(&mut d, &[("a  b\n\nc\td\r\n", WhiteSpace::Pre)]);
        let ps = process(&it, &d);
        assert_eq!(texts(&ps), ["a  b", "", "c\td"]);
        assert!(ps.iter().all(|p| p.forced_end));
        assert!(!ps[0].runs[0].wrap && !ps[0].runs[0].collapsible);
    }

    #[test]
    fn nowrap_collapses_without_wrap() {
        let mut d = Document::new();
        let it = items(&mut d, &[(" a   b ", WhiteSpace::Nowrap)]);
        let ps = process(&it, &d);
        assert_eq!(texts(&ps), ["a b "]);
        assert!(!ps[0].runs[0].wrap && ps[0].runs[0].collapsible);
    }

    #[test]
    fn run_lookup() {
        let mut d = Document::new();
        let it = items(
            &mut d,
            &[("ab", WhiteSpace::Normal), ("cd", WhiteSpace::Normal)],
        );
        let ps = process(&it, &d);
        assert_eq!(ps[0].run_at(1).map(|r| r.item), Some(0));
        assert_eq!(ps[0].run_at(2).map(|r| r.item), Some(1));
        assert_eq!(ps[0].run_at(4), None);
    }
    /// A text item with a first-line style that upper-cases.
    fn fl_item(doc: &mut Document, text: &str) -> InlineItem {
        let node = doc.create_text(text);
        let fl = ComputedStyle {
            text_transform: TextTransform::Uppercase,
            ..ComputedStyle::default()
        };
        InlineItem::Text {
            node,
            style: lode_css::SharedStyle::default(),
            generated: None,
            first_line: Some(lode_css::SharedStyle::new(fl)),
            option_selected: false,
            marker: false,
        }
    }

    #[test]
    fn first_line_styles_end_at_the_source_position() {
        let mut d = Document::new();
        let it = vec![fl_item(&mut d, "aa bb"), fl_item(&mut d, " cc dd")];
        // Without styles nothing changes.
        assert_eq!(texts(&process(&it, &d)), ["aa bb cc dd"]);
        // Up to the middle of the second item.
        let ps = process_with(&it, &d, Styling::until((1, 4)));
        assert_eq!(texts(&ps), ["AA BB CC ", "dd"]);
        assert!(ps[0].soft_end && ps[0].forced_end && !ps[1].soft_end);
        // The first-line runs are the items `len + index`, the others the items themselves.
        assert_eq!(
            ps[0].runs.iter().map(|r| r.item).collect::<Vec<_>>(),
            [2, 3]
        );
        assert_eq!(ps[1].runs.iter().map(|r| r.item).collect::<Vec<_>>(), [1]);
        // At the start of an item.
        let ps = process_with(&it, &d, Styling::until((1, 0)));
        assert_eq!(texts(&ps), ["AA BB", "cc dd"]);
        // Past the end: everything.
        let ps = process_with(&it, &d, Styling::until((2, 0)));
        assert_eq!(texts(&ps), ["AA BB CC DD"]);
        assert!(!ps[0].soft_end);
        // At the very start: nothing has the first-line style and no empty paragraph appears.
        let ps = process_with(&it, &d, Styling::until((0, 0)));
        assert_eq!(texts(&ps), ["aa bb cc dd"]);
    }

    #[test]
    fn the_end_of_the_first_line_at_a_forced_break_makes_no_extra_paragraph() {
        let mut d = Document::new();
        let it = vec![
            fl_item(&mut d, "aa"),
            InlineItem::LineBreak(lode_css::Clear::None),
            fl_item(&mut d, "bb"),
        ];
        let ps = process_with(&it, &d, Styling::until((1, 0)));
        assert_eq!(texts(&ps), ["AA", "bb"]);
        assert!(!ps[0].soft_end && ps[0].forced_end);
        let pre = ComputedStyle {
            white_space_collapse: WhiteSpace::Pre.collapse(),
            text_wrap_mode: lode_css::TextWrapMode::Nowrap,
            ..ComputedStyle::default()
        };
        let node = d.create_text("ab\ncd");
        let it = vec![InlineItem::Text {
            node,
            style: lode_css::SharedStyle::new(pre.clone()),
            generated: None,
            first_line: Some(lode_css::SharedStyle::new(pre)),
            option_selected: false,
            marker: false,
        }];
        let ps = process_with(&it, &d, Styling::until((0, 2)));
        assert_eq!(texts(&ps), ["ab", "cd"]);
        assert!(!ps[0].soft_end);
    }

    #[test]
    fn tracked_paragraphs_map_offsets_back_to_the_source() {
        let mut d = Document::new();
        let it = vec![fl_item(&mut d, "  aa   bb"), fl_item(&mut d, " cc")];
        let ps = process_with(&it, &d, Styling::probe());
        assert_eq!(texts(&ps), ["AA BB CC"]);
        let p = &ps[0];
        // After "AA " the source is after the collapsed spaces: item 0, byte 7 (before "bb").
        assert_eq!(p.source_after(3), Some((0, 7)));
        assert_eq!(p.source_after(2), Some((0, 4)));
        assert_eq!(p.source_after(8), Some((1, 3)));
        assert_eq!(p.source_after(0), Some((0, 2)));
        // Feeding the position back splits there.
        let ps = process_with(&it, &d, Styling::until((0, 7)));
        assert_eq!(texts(&ps), ["AA ", "bb cc"]);
    }
}
