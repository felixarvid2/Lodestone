//! Links to text: the fragment directive of a URL (`#:~:text=…`).
//!
//! What follows `:~:` in a fragment is for the browser, not for the page: it is taken off the
//! document's URL ([`take_directive`]), so `location`, `document.URL` and `hashchange` never show
//! it. Each `text=[prefix-,]start[,end][,-suffix]` names a passage of the page. The first one
//! that is found is scrolled to the middle of the viewport, and all that are found are marked.
//!
//! - **Text searched**: the rendered text of the page, as for find in page (the `find` module):
//!   case and accents do not matter, white space is one space. A `start` or `end` lies within one
//!   block; the passage from `start` to `end` may cross blocks, and `prefix` and `suffix` may be
//!   in the block before and after. Terms are whole words, except in scripts that write no
//!   spaces between words.
//! - **Closed content**: text in a closed `<details>` or `hidden=until-found` is revealed when
//!   nothing is found without it.
//! - **When**: at the commit, and again after each layout until something is found, the page is
//!   scrolled or [`PATIENCE`] is over: scripts bring much of today's text. Until then an ordinary
//!   fragment before the `:~:` decides where the page stands.
//! - **Who**: the page only, never the document of a frame, and not when the page itself sent the
//!   view to another origin (script, a form, a refresh): whether the text was found shows in the scroll position, which another
//!   page could learn from.
//! - **Caps**: [`MAX_DIRECTIVES`] directives, terms of [`crate::find::MAX_QUERY_CHARS`] chars, and
//!   [`MAX_WORK`] compared chars per search.
//!
//! - **Style**: the highlight properties of `::target-text` rules on the passage's element and
//!   its ancestors style the mark (CSS Pseudo-Elements 4); the defaults are Chromium's violet
//!   background and black text. Rules are inherited along the flat tree, nearer ancestors first.
//! - **Not supported**: word boundaries by dictionary.

use std::time::Duration;

use lode_css::Color;
use lode_dom::NodeId;
use url::Url;

use crate::find::{Cell, FindOptions, Match};
use crate::{NavigationCause, Page, View};

/// Most `text=` directives of one URL.
pub(crate) const MAX_DIRECTIVES: usize = 32;
/// Most chars compared by one search.
const MAX_WORK: usize = 64_000_000;
/// How long the text is waited for.
const PATIENCE: Duration = Duration::from_secs(5);
/// The colours of a passage: Chromium's.
pub(crate) const BACKGROUND: Color = Color {
    r: 0xE9,
    g: 0xD2,
    b: 0xFD,
    a: 0xFF,
};
pub(crate) const TEXT: Color = Color {
    r: 0,
    g: 0,
    b: 0,
    a: 0xFF,
};

/// Takes the fragment directive (what follows `:~:`) off `url`.
pub(crate) fn take_directive(url: &mut Url) -> Option<String> {
    lode_js::dom::navigation::take_fragment_directive(url)
}

/// Whether the user (or the program around the view) asked for a navigation. A page can start
/// the others by itself, and would learn from them whether another origin's page has a text.
pub(crate) fn by_user(cause: NavigationCause) -> bool {
    !matches!(
        cause,
        NavigationCause::Script | NavigationCause::FormSubmit | NavigationCause::Refresh
    )
}

/// One `text=` directive, its terms ready to compare. Empty terms are absent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Directive {
    prefix: Vec<char>,
    start: Vec<char>,
    end: Vec<char>,
    suffix: Vec<char>,
    /// `start` as written.
    text: String,
}

/// The passages a URL asks for, and what was found of them.
#[derive(Default)]
pub(crate) struct TextFragments {
    wanted: Vec<Directive>,
    found: Vec<Match>,
    /// Until when to look, and the scroll position that shows nobody scrolled.
    waits: Option<(std::time::Instant, f32)>,
}

impl TextFragments {
    /// The passages found.
    pub(crate) fn found(&self) -> &[Match] {
        &self.found
    }
}

const OPTIONS: FindOptions = FindOptions {
    case_sensitive: false,
    whole_word: false,
    ignore_accents: true,
    regex: false,
};

fn parse(directive: &str) -> Vec<Directive> {
    directive
        .split('&')
        .filter_map(|part| parse_text(part.strip_prefix("text=")?))
        .take(MAX_DIRECTIVES)
        .collect()
}

fn parse_text(value: &str) -> Option<Directive> {
    let term = |raw: &str| {
        let text = crate::fragment::percent_decode(raw);
        let mut out = crate::find::normalize_query(&text, OPTIONS);
        while out.last() == Some(&' ') {
            out.pop();
        }
        let from = out.iter().position(|&c| c != ' ').unwrap_or(0);
        out.drain(..from);
        (!out.is_empty()).then_some(out)
    };
    let mut terms: Vec<&str> = value.split(',').collect();
    let mut out = Directive::default();
    if terms.len() > 1
        && let Some(prefix) = terms[0].strip_suffix('-')
    {
        out.prefix = term(prefix)?;
        terms.remove(0);
    }
    if terms.len() > 1
        && let Some(suffix) = terms.last().and_then(|t| t.strip_prefix('-'))
    {
        out.suffix = term(suffix)?;
        terms.pop();
    }
    out.text = crate::fragment::percent_decode(terms[0]);
    match terms[..] {
        [start] => out.start = term(start)?,
        [start, end] => {
            out.start = term(start)?;
            out.end = term(end)?;
        }
        _ => return None,
    }
    Some(out)
}

/// Whether text written in the script of `c` has no spaces between its words.
fn unspaced(c: char) -> bool {
    matches!(c as u32,
        0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x3040..=0x30FF | 0x31F0..=0x31FF
        | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF)
}

/// Text to search: the blocks of the page one after another, each ended by a [`BREAK`].
struct Text {
    cells: Vec<Cell>,
    work: usize,
}

/// Between two blocks; no term has it, for white space is a space.
const BREAK: char = '\n';

impl Text {
    fn new(blocks: Vec<Vec<Cell>>) -> Text {
        let mut cells: Vec<Cell> = Vec::new();
        for block in blocks {
            let from = cells.len();
            for cell in block {
                let again = cell.ch == ' ' && cells[from..].last().is_none_or(|c| c.ch == ' ');
                if !again && !crate::find::accent(cell.ch) {
                    cells.push(cell);
                }
            }
            if let Some(last) = cells[from..].last() {
                let end = last.followed_by(BREAK);
                cells.push(end);
            }
        }
        Text {
            cells,
            work: MAX_WORK,
        }
    }

    /// Whether a word can begin or end between the chars before and at `i`.
    fn boundary(&self, i: usize) -> bool {
        let (Some(a), Some(b)) = (
            i.checked_sub(1).map(|p| self.cells[p].ch),
            self.cells.get(i),
        ) else {
            return true;
        };
        let b = b.ch;
        !crate::find::is_word(a) || !crate::find::is_word(b) || unspaced(a) || unspaced(b)
    }

    /// The end of `term` when it is at `i`.
    fn at(&mut self, i: usize, term: &[char], bound: (bool, bool)) -> Option<usize> {
        let mut n = 0;
        for (cell, &c) in self.cells.get(i..)?.iter().zip(term) {
            n += 1;
            if cell.ch != c {
                break;
            }
        }
        self.work = self.work.saturating_sub(n.max(1));
        let end = i + term.len();
        let same = n == term.len() && self.cells.get(end - 1)?.ch == *term.last()?;
        (same && (!bound.0 || self.boundary(i)) && (!bound.1 || self.boundary(end))).then_some(end)
    }

    /// The first `term` at or after `from`.
    fn next(&mut self, from: usize, term: &[char], bound: (bool, bool)) -> Option<(usize, usize)> {
        for i in from..self.cells.len() {
            if self.work == 0 {
                return None;
            }
            if let Some(end) = self.at(i, term, bound) {
                return Some((i, end));
            }
        }
        None
    }

    /// `i`, or the first char after it that is no white space.
    fn skip_space(&self, mut i: usize) -> usize {
        while (self.cells.get(i)).is_some_and(|c| c.ch == ' ' || c.ch == BREAK) {
            i += 1;
        }
        i
    }

    fn suffix_follows(&mut self, i: usize, d: &Directive) -> bool {
        d.suffix.is_empty() || {
            let next = self.skip_space(i);
            self.at(next, &d.suffix, (false, true)).is_some()
        }
    }

    /// The passage `d` names.
    fn find(&mut self, d: &Directive) -> Option<(usize, usize)> {
        let whole = !d.end.is_empty() || d.suffix.is_empty();
        let mut from = 0;
        loop {
            let (start, end) = if d.prefix.is_empty() {
                let hit = self.next(from, &d.start, (true, whole))?;
                from = hit.0 + 1;
                hit
            } else {
                let (at, end) = self.next(from, &d.prefix, (true, false))?;
                from = at + 1;
                let start = self.skip_space(end);
                match self.at(start, &d.start, (false, whole)) {
                    Some(end) => (start, end),
                    None => continue,
                }
            };
            if d.end.is_empty() {
                if self.suffix_follows(end, d) {
                    return Some((start, end));
                }
                continue;
            }
            let mut after = end;
            loop {
                // No end after this start: none after a later one either.
                let (at, end) = self.next(after, &d.end, (true, d.suffix.is_empty()))?;
                if self.suffix_follows(end, d) {
                    return Some((start, end));
                }
                after = at + 1;
            }
        }
    }
}

impl Page {
    /// Looks for the passages that are not found yet; whether there is a first one now.
    fn find_text_fragments(&mut self) -> bool {
        let blocks = crate::find::blocks(&self.document, &self.styles, &self.layout, OPTIONS);
        let mut text = Text::new(blocks);
        let f = &mut self.text_fragments;
        f.found = f
            .wanted
            .iter()
            .filter_map(|d| {
                let (a, b) = text.find(d)?;
                Some(crate::find::pieces(&text.cells[a..b]))
            })
            .filter(|m| !m.is_empty())
            .collect();
        !f.found.is_empty()
    }
}

impl View {
    /// Marks and shows the text `directive` names (none: takes the marks of an earlier one
    /// away). Returns the page offset to scroll to, `None` when no text is found.
    pub(crate) fn show_text_fragment(&mut self, directive: Option<&str>) -> Option<f32> {
        let page = self.page.as_mut()?;
        let wanted = directive.map_or_else(Vec::new, parse);
        let marked = !page.text_fragments.found.is_empty();
        page.text_fragments = TextFragments {
            wanted,
            ..Default::default()
        };
        if page.text_fragments.wanted.is_empty() {
            if marked {
                self.offsets_changed();
            }
            return None;
        }
        self.seek_text_fragment()
    }

    fn seek_text_fragment(&mut self) -> Option<f32> {
        let page = self.page.as_mut()?;
        if !page.find_text_fragments() {
            // Closed content is not laid out.
            let hidden = page.text_fragments.wanted.iter().find_map(|d| {
                crate::fragment::first_text_match(&page.document, &page.styles, d.text.trim())
            })?;
            self.reveal_until_found(hidden);
            if !self.page.as_mut()?.find_text_fragments() {
                return None;
            }
        }
        let page = self.page.as_ref()?;
        let first = page.text_fragments.found.first()?;
        let (node, rect) = crate::find::place(&page.document, &page.styles, &page.layout, first)?;
        // A passage that fits is centred as a whole.
        let end: Match = first.last().copied().into_iter().collect();
        let end = crate::find::place(&page.document, &page.styles, &page.layout, &end);
        let bottom = end.map_or(0.0, |(_, r)| r.y + r.height);
        let port = self.viewport.css_size().height;
        let tall = (bottom - rect.y).max(rect.height);
        let shown = self.reveal_match(&[], node, rect)?;
        self.offsets_changed();
        Some((shown.y + tall.min(port) / 2.0 - port / 2.0).max(0.0))
    }

    /// The text was not there at the commit: looks again after a layout (see the module).
    pub(crate) fn await_text_fragment(&mut self) {
        let until = std::time::Instant::now() + PATIENCE;
        let y = self.scroll_y;
        if let Some(page) = self.page.as_mut()
            && !page.text_fragments.wanted.is_empty()
            && page.text_fragments.found.is_empty()
        {
            page.text_fragments.waits = Some((until, y));
        }
    }

    pub(crate) fn retry_text_fragment(&mut self) {
        let Some((until, y)) = self.page.as_ref().and_then(|p| p.text_fragments.waits) else {
            return;
        };
        if self.scroll_y != y || std::time::Instant::now() > until {
            if let Some(page) = self.page.as_mut() {
                page.text_fragments.waits = None;
            }
            return;
        }
        if let Some(y) = self.seek_text_fragment() {
            if let Some(page) = self.page.as_mut() {
                page.text_fragments.waits = None;
            }
            self.set_scroll(y);
            self.save_scroll();
            self.invalidate_frame();
        }
    }
}

/// The nodes of the passages found (kept alive as those of a find are).
pub(crate) fn nodes(f: &TextFragments) -> impl Iterator<Item = NodeId> + '_ {
    f.found.iter().flatten().map(|p| p.node())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(blocks: &[&str]) -> Text {
        let node = lode_dom::Document::new().create_text("x");
        Text::new(
            blocks
                .iter()
                .map(|b| crate::find::cells_of(node, b, OPTIONS))
                .collect(),
        )
    }

    fn find(blocks: &[&str], directive: &str) -> Option<String> {
        let mut text = text(blocks);
        let d = parse_text(directive)?;
        let (a, b) = text.find(&d)?;
        Some(text.cells[a..b].iter().map(|c| c.ch).collect())
    }

    #[test]
    fn a_directive_has_up_to_four_terms() {
        let d = parse_text("a%20b-,c,d,-e%2Cf").unwrap();
        let term = |t: &[char]| t.iter().collect::<String>();
        assert_eq!(
            [&d.prefix, &d.start, &d.end, &d.suffix].map(|t| term(t)),
            ["a b", "c", "d", "e,f"]
        );
        for bad in ["", ",", "a,b,c", "a-,", "-,a", "a-,b,c,d,-e", "%20"] {
            assert_eq!(parse_text(bad), None, "{bad}");
        }
        assert_eq!(parse("text=a&x=b&text=&text=c").len(), 2);
        assert_eq!(parse(&"text=a&".repeat(100)).len(), MAX_DIRECTIVES);
    }

    #[test]
    fn terms_are_whole_words_whatever_their_case_and_accents() {
        let page = ["The cats sat", "A cat; an \u{e5}l"];
        assert_eq!(find(&page, "CAT").as_deref(), Some("cat"));
        assert_eq!(find(&page, "at"), None);
        assert_eq!(find(&page, "al").as_deref(), Some("al"));
        assert_eq!(find(&page, "sat a"), None, "one block");
        // Scripts without spaces have no words to tell apart here.
        assert_eq!(
            find(&["\u{6771}\u{4eac}\u{90fd}"], "\u{4eac}").as_deref(),
            Some("\u{4eac}")
        );
    }

    #[test]
    fn what_stands_around_a_passage_picks_it() {
        let page = ["one alpha two", "three alpha four", "alpha five"];
        assert_eq!(
            find(&page, "alpha,five").as_deref(),
            Some("alpha two\nthree alpha four\nalpha five")
        );
        assert_eq!(
            find(&page, "three-,alpha,four").as_deref(),
            Some("alpha four")
        );
        assert_eq!(find(&page, "four-,alpha,-five").as_deref(), Some("alpha"));
        assert_eq!(find(&page, "alpha,-six"), None);
        assert_eq!(find(&page, "alpha,six"), None);
    }

    #[test]
    fn a_search_has_a_limit() {
        let long = "a ".repeat(50_000);
        let mut t = text(&[&long]);
        t.work = 1000;
        assert_eq!(t.find(&parse_text("a%20a%20b").unwrap()), None);
        assert_eq!(t.work, 0);
    }
}
