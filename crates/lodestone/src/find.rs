//! Find in page.
//!
//! [`View::find`] searches the **rendered text** of the document (the text layout made of each
//! text node, the model of the `selection` module: white space collapsed as `white-space` says,
//! `text-transform` applied, soft wraps dropped) and highlights the matches. A match is a list of
//! pieces `(text node, char range of its rendered text)`, so it is independent of how the text
//! is split into fragments and lines.
//!
//! - **Text searched**: the text of the visible fragments, in layout (tree) order, one *block* at
//!   a time (a box with lines; an inline-block is a block of its own and splits the text of the
//!   line around it). A match may span inline element boundaries (`<b>foo</b>bar` matches
//!   `foobar`) and a soft line wrap (the wrap counts as one space), but never two blocks.
//!   `display: none` text and closed `<details>` content have no boxes and are not searched;
//!   `visibility: hidden` text is not searched either and ends the text before it (nothing
//!   matches across it). `user-select: none` text **is** searched, as in browsers. Generated
//!   content, list markers, placeholders and passwords are excluded. Rendered text
//!   field values and selected option labels participate independently of selection.
//! - **Comparison**: every white space char (including U+00A0 and a newline of preformatted
//!   text) counts as a plain space, and a run of white space in the *query* is one space. Case
//!   folding (unless [`FindOptions::case_sensitive`]) is the simple one-to-one Unicode
//!   lowercase mapping: a char whose lowercase form is several chars (`İ`) is left as it is, and
//!   accents matter by default. With `ignore_accents` canonical combining marks are skipped.
//!   Highlights still cover the original spelling. Matches do not overlap: the search goes
//!   on after the end of a match. With [`FindOptions::whole_word`], the chars next to the match
//!   must not be alphanumeric or `_` (the edge of the text, a space or a block boundary are
//!   fine).
//! - **Caps**: [`MAX_MATCHES`] matches are counted and highlighted (the search stops there,
//!   the page's and every frame's together); a query longer than [`MAX_QUERY_CHARS`] chars finds
//!   nothing; at most [`MAX_CELLS`] chars of each document are searched (the rest of a very long
//!   document is ignored). Literal search is linear. Regex searches share
//!   a 4 MiB suffix-scan budget across the page, including frames.
//! - **Frames**: the `<iframe>` documents are searched too (each one as above), and their
//!   matches count together with the page's, in document tree order: a frame's matches sit at
//!   its `<iframe>`, so a match of the page's text before the element comes before the frame's
//!   matches and one after it comes after them (nested frames likewise, before the next
//!   sibling). A frame that shows no document contributes nothing.
//! - **Highlight**: every match is painted behind its glyphs with [`MATCH_BACKGROUND`] (yellow),
//!   the active one with [`ACTIVE_BACKGROUND`] (orange), through `TextFragment::find` marks the
//!   painter draws below the selection highlight, so both coexist. Each document paints its own
//!   matches in its own display list.
//! - **Navigation**: the first [`View::find`] activates the first match whose line starts at or
//!   below the top of the viewport (the first match of the find when there is none),
//!   [`View::find_next`] and [`View::find_previous`] cycle with wrap-around across the page and
//!   every frame. The active match is scrolled into view through its document's scroll
//!   containers and its own scroll, then each enclosing frame's, and then the page (centred
//!   vertically when it was outside the viewport; nothing moves when it is already visible).
//!   "At or below the viewport top" is measured in the painted (scrolled) layout; for a frame
//!   the position of its content box in the page is the iframe's in the page's layout, so the
//!   page's scroll containers above an `<iframe>` are not taken into account (a documented
//!   simplification), and the page scrolls the outermost `<iframe>` into view rather than the
//!   exact match inside it.
//! - **Lifetime**: the matches are recomputed after every relayout (resize, DOM mutation,
//!   stylesheet load) of the page or of a frame; the active index is kept when it still
//!   exists, else it is the last match. A navigation to a new document drops the find, and so
//!   does a frame that loads another document; [`View::stop_finding`] clears it.
//!
//! Not supported: regular expressions, form field values or matches across blocks.

use std::collections::HashMap;

use lode_css::Color;
use lode_dom::{Document, NodeId, NodeMap, NodeSet};
use lode_layout::{LayoutTree, Rect, TextSelection};

use crate::frames::FrameSet;
use crate::selection::{Run, boundaries};
use crate::{Page, View};

/// Most matches counted and highlighted.
pub const MAX_MATCHES: usize = 1000;
/// Longest query, in chars (after white space is collapsed); a longer one finds nothing.
pub const MAX_QUERY_CHARS: usize = 256;
/// Most chars of the document that are searched.
pub const MAX_CELLS: usize = 4_000_000;

/// Highlight of a match: `#FFFF00` at alpha 0.6.
pub const MATCH_BACKGROUND: Color = Color {
    r: 0xFF,
    g: 0xFF,
    b: 0x00,
    a: 0x99,
};
/// Highlight of the active match: `#FF9632` at alpha 0.8.
pub const ACTIVE_BACKGROUND: Color = Color {
    r: 0xFF,
    g: 0x96,
    b: 0x32,
    a: 0xCC,
};

/// How [`View::find`] compares text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FindOptions {
    /// Compare chars exactly (default: simple lowercase folding).
    pub case_sensitive: bool,
    /// Only match whole words (see the `find` module documentation).
    pub whole_word: bool,
    /// Compare base characters, skipping marks with nonzero canonical
    /// combining class. No compatibility folding or transliteration.
    pub ignore_accents: bool,
    /// Match a regex-lite pattern. Invalid expressions yield no matches.
    /// Case folding follows regex-lite (ASCII). Empty matches are ignored.
    pub regex: bool,
}

/// The outcome of a find command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindResult {
    /// Number of matches (at most [`MAX_MATCHES`]).
    pub matches: usize,
    /// Index (from 0) of the active match; `None` without matches.
    pub active: Option<usize>,
}

/// A part of a match inside one text node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    node: NodeId,
    start: usize,
    end: usize,
}

pub(crate) type Match = Vec<Piece>;

/// A match's place in the find: the iframes from the page down to its document (empty for the
/// page) and its index among that document's own matches.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Spot {
    path: Vec<NodeId>,
    index: usize,
}

/// The find of one document (the page's or a frame's): its matches in layout order, and the
/// index of the active one (only one match of the whole find is active).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LocalFind {
    matches: Vec<Match>,
    active: Option<usize>,
}

impl LocalFind {
    /// The text nodes the matches are in (the engine keeps the page's alive, see
    /// `View::collect_garbage`).
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.matches.iter().flatten().map(|p| p.node)
    }

    /// The index of the active match among the document's own.
    pub(crate) fn active(&self) -> Option<usize> {
        self.active
    }

    /// Makes `active` the document's active match.
    pub(crate) fn set_active(&mut self, active: Option<usize>) {
        self.active = active;
    }
}

/// The find in progress, over the page's and every frame's rendered text (see the module
/// documentation).
pub(crate) struct FindState {
    query: String,
    options: FindOptions,
    /// The matches of the page and of every frame's document in tree order: a frame's matches
    /// sit at its `<iframe>`.
    spots: Vec<Spot>,
    /// Index (from 0) of the active match in `spots`.
    active: Option<usize>,
}

/// One document's matches, with what orders them against the matches of its frames.
struct DocMatches {
    /// The iframes from the page down to this document (empty for the page).
    path: Vec<NodeId>,
    matches: Vec<Match>,
    /// The document-order index of each match's first text node; empty unless the document
    /// has frames, which then merge into the order.
    keys: Vec<usize>,
    /// The frames of the document that show one, in document order, as the document-order
    /// index of their `<iframe>` and the index of their entry in the list.
    children: Vec<(usize, usize)>,
}

/// One searched char: the (comparison form of the) char and where it came from; `off` is
/// `VIRTUAL` for the space that stands for a soft wrap.
#[derive(Clone, Copy)]
pub(crate) struct Cell {
    pub(crate) ch: char,
    node: NodeId,
    off: u32,
}

const VIRTUAL: u32 = u32::MAX;

impl Cell {
    /// A cell of no text that stands after this one, as `ch`.
    pub(crate) fn followed_by(&self, ch: char) -> Cell {
        Cell {
            ch,
            node: self.node,
            off: VIRTUAL,
        }
    }
}

impl Piece {
    pub(crate) fn node(&self) -> NodeId {
        self.node
    }

    /// The chars of the node's rendered text.
    pub(crate) fn range(&self) -> (usize, usize) {
        (self.start, self.end)
    }
}

pub(crate) fn accent(c: char) -> bool {
    !c.is_ascii() && icu_normalizer::properties::CanonicalCombiningClassMap::new().get_u8(c) != 0
}

// One cell per original character. Keep multi-starter decompositions
// (e.g. Hangul) intact. A combining mark in its own cell is skipped
// during comparison, but remains in the source range for highlighting.
fn base(c: char) -> char {
    if c.is_ascii() || accent(c) {
        return c;
    }
    let nfd = icu_normalizer::DecomposingNormalizer::new_nfd();
    let mut bases = nfd
        .normalize_iter(std::iter::once(c))
        .filter(|&ch| !accent(ch));
    match (bases.next(), bases.next()) {
        (Some(ch), None) => ch,
        _ => c,
    }
}

fn fold(c: char, options: FindOptions) -> char {
    let c = if options.ignore_accents { base(c) } else { c };
    if c.is_whitespace() {
        return ' ';
    }
    if options.case_sensitive || options.regex {
        return c;
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

/// The query as chars to compare (white space runs collapsed); empty when it is empty or over
/// [`MAX_QUERY_CHARS`].
pub(crate) fn normalize_query(query: &str, options: FindOptions) -> Vec<char> {
    if options.regex {
        if query.chars().take(MAX_QUERY_CHARS + 1).count() > MAX_QUERY_CHARS {
            return Vec::new();
        }
        return query
            .chars()
            .filter(|&c| !options.ignore_accents || !accent(c))
            .map(|c| if options.ignore_accents { base(c) } else { c })
            .collect();
    }
    let mut out: Vec<char> = Vec::new();
    for c in query.chars() {
        let c = fold(c, options);
        if options.ignore_accents && accent(c) {
            continue;
        }
        if c == ' ' && out.last() == Some(&' ') {
            continue;
        }
        out.push(c);
        if out.len() > MAX_QUERY_CHARS {
            return Vec::new();
        }
    }
    out
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Matches of `needle` in `text` (KMP: linear, non-overlapping), at most `room`, as index ranges.
fn search(
    text: &[Cell],
    needle: &[char],
    options: FindOptions,
    room: usize,
) -> Vec<(usize, usize)> {
    let m = needle.len();
    let mut out = Vec::new();
    if m == 0 || text.len() < m || room == 0 {
        return out;
    }
    // Only decomposed input needs an index (one u32 per original cell
    // at most). A match ends at the next base, including trailing marks.
    let indices = (options.ignore_accents && text.iter().any(|c| accent(c.ch))).then(|| {
        text.iter()
            .enumerate()
            .filter(|(_, c)| !accent(c.ch))
            .map(|(i, _)| i as u32)
            .collect::<Vec<_>>()
    });
    let len = indices.as_ref().map_or(text.len(), Vec::len);
    let source = |i: usize| {
        indices
            .as_ref()
            .map_or(i, |map| map.get(i).map_or(text.len(), |&p| p as usize))
    };
    let mut fail = vec![0usize; m];
    let mut k = 0;
    for i in 1..m {
        while k > 0 && needle[i] != needle[k] {
            k = fail[k - 1];
        }
        if needle[i] == needle[k] {
            k += 1;
        }
        fail[i] = k;
    }
    let mut k = 0;
    for i in 0..len {
        let cell = &text[source(i)];
        while k > 0 && cell.ch != needle[k] {
            k = fail[k - 1];
        }
        if cell.ch == needle[k] {
            k += 1;
        }
        if k == m {
            let start = i + 1 - m;
            let ok = !options.whole_word
                || ((start == 0 || !is_word(text[source(start - 1)].ch))
                    && (i + 1 == len || !is_word(text[source(i + 1)].ch)));
            if ok {
                out.push((source(start), source(i + 1)));
                if out.len() >= room {
                    break;
                }
                k = 0;
            } else {
                k = fail[k - 1];
            }
        }
    }
    out
}

/// The pieces of a match's cells (virtual spaces are not part of a piece).
pub(crate) fn pieces(cells: &[Cell]) -> Match {
    let mut out: Match = Vec::new();
    for c in cells.iter().filter(|c| c.off != VIRTUAL) {
        let off = c.off as usize;
        match out.last_mut() {
            Some(p) if p.node == c.node && p.end == off => p.end = off + 1,
            _ => out.push(Piece {
                node: c.node,
                start: off,
                end: off + 1,
            }),
        }
    }
    out
}

// Keep exactly the same run order as selection for painting. Only the find
// walk assigns character offsets to visible, non-secret control values.
pub(crate) fn collect_runs<'a>(
    doc: &'a Document,
    styles: &'a lode_css::StyledDocument,
    layout: &'a LayoutTree,
) -> Vec<Run<'a>> {
    use lode_dom::forms::{InputType, control_text, input_type};
    let mut runs = crate::selection::collect_runs(doc, styles, layout);
    let mut offsets = HashMap::<NodeId, Option<usize>>::new();
    for r in &mut runs {
        if r.len != 0 {
            continue;
        }
        let Some(el) = doc.element(r.node) else {
            continue;
        };
        if !matches!(el.name.as_str(), "input" | "textarea" | "select") {
            continue;
        }
        let offset = offsets.entry(r.node).or_insert_with(|| {
            if el.name.as_str() == "input"
                && !input_type(el).is_some_and(|ty| ty.is_text_field() && ty != InputType::Password)
            {
                return None;
            }
            let value = control_text(doc, r.node)?;
            (!value.placeholder && !value.text.is_empty()).then_some(0)
        });
        if let Some(start) = offset {
            r.start = *start;
            r.len = r.frag.text.chars().count();
            *start += r.len;
        }
    }
    runs
}

struct Pattern {
    re: regex_lite::Regex,
    remaining: usize,
}

impl Pattern {
    fn new(needle: &[char], options: FindOptions) -> Option<Self> {
        let re = regex_lite::RegexBuilder::new(&needle.iter().collect::<String>())
            .case_insensitive(!options.case_sensitive)
            .size_limit(64 * 1024)
            .nest_limit(32)
            .build()
            .ok()?;
        Some(Self {
            re,
            remaining: 4 * 1024 * 1024,
        })
    }

    fn ranges(&mut self, cells: &[Cell], options: FindOptions, room: usize) -> Vec<(usize, usize)> {
        // Charge every attempted search for its entire remaining suffix.
        // This bounds repeated scans even for a greedy alternative that fails late.
        let mut out = Vec::new();
        if self.remaining == 0 || cells.is_empty() {
            return out;
        }
        let mut text = String::new();
        let mut positions = Vec::new();
        for (i, c) in cells.iter().enumerate() {
            if options.ignore_accents && accent(c.ch) {
                continue;
            }
            if text.len() + c.ch.len_utf8() > self.remaining {
                self.remaining = 0;
                return out;
            }
            positions.push((text.len() as u32, i as u32));
            text.push(c.ch);
        }
        positions.push((text.len() as u32, cells.len() as u32));
        let offset =
            |n: usize| positions[positions.partition_point(|&(b, _)| (b as usize) < n)].1 as usize;
        let mut from = 0;
        while from < text.len() && out.len() < room {
            let cost = text.len() - from;
            if self.remaining < cost {
                self.remaining = 0;
                break;
            }
            self.remaining -= cost;
            let Some(m) = self.re.find_at(&text, from) else {
                break;
            };
            if m.is_empty() {
                let Some(next) = text[m.end()..].chars().next() else {
                    break;
                };
                from = m.end() + next.len_utf8();
                continue;
            }
            from = m.end();
            if options.whole_word
                && (text[..m.start()].chars().next_back().is_some_and(is_word)
                    || text[m.end()..].chars().next().is_some_and(is_word))
            {
                continue;
            }
            out.push((offset(m.start()), offset(m.end())));
        }
        out
    }
}

/// The rendered text of `doc`, one list per block in layout order (see the module documentation).
pub(crate) fn blocks(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    layout: &LayoutTree,
    options: FindOptions,
) -> Vec<Vec<Cell>> {
    let runs = collect_runs(doc, styles, layout);
    // Open segment per block: (order key, cells, line of the last run).
    let mut open: HashMap<usize, (usize, Vec<Cell>, usize)> = HashMap::new();
    let mut done: Vec<(usize, Vec<Cell>)> = Vec::new();
    let mut total = 0usize;
    for (i, r) in runs.iter().enumerate() {
        if r.len == 0 {
            continue;
        }
        if !r.frag.visible {
            if let Some((key, cells, _)) = open.remove(&r.block) {
                done.push((key, cells));
            }
            continue;
        }
        if total >= MAX_CELLS {
            break;
        }
        let entry = open
            .entry(r.block)
            .or_insert_with(|| (i, Vec::new(), r.line_no));
        let text = &r.frag.text;
        if let Some(last) = entry.1.last()
            && entry.2 != r.line_no
            && last.ch != ' '
            && !text.starts_with(char::is_whitespace)
        {
            total += 1;
            entry.1.push(Cell {
                ch: ' ',
                node: last.node,
                off: VIRTUAL,
            });
        }
        entry.2 = r.line_no;
        for (k, c) in text.chars().take(MAX_CELLS - total).enumerate() {
            entry.1.push(Cell {
                ch: fold(c, options),
                node: r.node,
                off: (r.start + k).min(VIRTUAL as usize - 1) as u32,
            });
        }
        total += r.len;
    }
    done.extend(open.into_values().map(|(k, c, _)| (k, c)));
    done.sort_by_key(|(k, _)| *k);
    done.into_iter().map(|(_, cells)| cells).collect()
}

/// All matches of `needle` in `doc`'s rendered text, in layout order, at most `room`.
fn find_matches(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    layout: &LayoutTree,
    needle: &[char],
    options: FindOptions,
    room: usize,
    pattern: &mut Option<Pattern>,
) -> Vec<Match> {
    if needle.is_empty() || room == 0 {
        return Vec::new();
    }
    let done = blocks(doc, styles, layout, options);
    let mut out: Vec<Match> = Vec::new();
    for cells in &done {
        let left = room - out.len();
        let ranges = match pattern {
            Some(p) if p.remaining == 0 => break,
            Some(p) => p.ranges(cells, options, left),
            None => search(cells, needle, options, left),
        };
        for (a, b) in ranges {
            out.push(pieces(&cells[a..b]));
        }
        if out.len() >= room {
            break;
        }
    }
    out
}

/// The search of the page's and of every frame's text for one find.
struct DocSearch<'a> {
    needle: &'a [char],
    pattern: Option<Pattern>,
    options: FindOptions,
    /// Most matches still to find.
    room: usize,
    /// The iframes from the page down to the document being searched.
    path: Vec<NodeId>,
    out: Vec<DocMatches>,
}

impl DocSearch<'_> {
    /// Collects the matches of `doc` and of the documents of its frames (`frames`), a frame's
    /// at its `<iframe>`.
    fn collect(
        &mut self,
        doc: &Document,
        styles: &lode_css::StyledDocument,
        layout: &LayoutTree,
        frames: &FrameSet,
    ) {
        if self.room == 0 {
            return;
        }
        let entry = self.out.len();
        let matches = find_matches(
            doc,
            styles,
            layout,
            self.needle,
            self.options,
            self.room,
            &mut self.pattern,
        );
        self.room -= matches.len();
        self.out.push(DocMatches {
            path: self.path.clone(),
            matches,
            keys: Vec::new(),
            children: Vec::new(),
        });
        let children = frames.frame_docs(doc);
        if children.is_empty() {
            return;
        }
        // The position of every node in the document, to order the matches against the frames.
        let order: NodeMap<usize> = doc
            .descendants(doc.root())
            .enumerate()
            .map(|(i, n)| (n, i))
            .collect();
        self.out[entry].keys = self.out[entry]
            .matches
            .iter()
            .map(|m| {
                m.first()
                    .and_then(|p| order.get(&p.node))
                    .copied()
                    .unwrap_or(usize::MAX)
            })
            .collect();
        let mut slots = Vec::with_capacity(children.len());
        for (key, iframe, frame) in children {
            if self.room == 0 {
                break;
            }
            let nested = self.out.len();
            let (document, styles, layout, frames) = frame.parts();
            self.path.push(iframe);
            self.collect(document, styles, layout, frames);
            self.path.pop();
            slots.push((key, nested));
        }
        self.out[entry].children = slots;
    }
}

/// The matches of `docs` in tree order: a frame's matches sit at its `<iframe>`.
fn tree_order(docs: &[DocMatches]) -> Vec<Spot> {
    fn add(docs: &[DocMatches], i: usize, out: &mut Vec<Spot>) {
        let d = &docs[i];
        if d.children.is_empty() {
            let path = d.path.clone();
            out.extend((0..d.matches.len()).map(|index| Spot {
                path: path.clone(),
                index,
            }));
            return;
        }
        // The document's matches and its frames, ordered by their place in the document (a
        // stable sort keeps the layout order of two matches of one node).
        let mut items: Vec<(usize, Option<usize>, Option<usize>)> = Vec::new();
        for (m, key) in d.keys.iter().enumerate() {
            items.push((*key, Some(m), None));
        }
        for &(key, child) in &d.children {
            items.push((key, None, Some(child)));
        }
        items.sort_by_key(|it| it.0);
        for (_, m, child) in items {
            match (m, child) {
                (Some(m), _) => out.push(Spot {
                    path: d.path.clone(),
                    index: m,
                }),
                (None, Some(child)) => add(docs, child, out),
                (None, None) => {}
            }
        }
    }
    let mut out = Vec::new();
    if !docs.is_empty() {
        add(docs, 0, &mut out);
    }
    out
}

impl Page {
    /// The matches of the page and of every frame's document for `query`, in tree order, and
    /// the documents themselves.
    fn find_documents(&self, query: &str, options: FindOptions) -> (Vec<Spot>, Vec<DocMatches>) {
        let needle = normalize_query(query, options);
        if needle.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let pattern = if options.regex {
            let Some(p) = Pattern::new(&needle, options) else {
                return (Vec::new(), Vec::new());
            };
            Some(p)
        } else {
            None
        };
        let mut search = DocSearch {
            pattern,
            needle: &needle,
            options,
            room: MAX_MATCHES,
            path: Vec::new(),
            out: Vec::new(),
        };
        search.collect(&self.document, &self.styles, &self.layout, &self.subframes);
        let spots = tree_order(&search.out);
        (spots, search.out)
    }

    /// Makes each document's find `docs` (which *is* the active one for painting). Returns
    /// whether a frame's marks changed.
    fn set_find_documents(
        &mut self,
        docs: &[DocMatches],
        spots: &[Spot],
        active: Option<usize>,
    ) -> bool {
        let mut per_doc = vec![None; docs.len()];
        if let Some(s) = active.and_then(|a| spots.get(a))
            && let Some(i) = docs.iter().position(|d| d.path == s.path)
        {
            per_doc[i] = Some(s.index);
        }
        let mut locals: Vec<(Vec<NodeId>, LocalFind)> = Vec::new();
        let mut page_local = None;
        for (i, d) in docs.iter().enumerate() {
            let local = LocalFind {
                matches: d.matches.clone(),
                active: per_doc[i],
            };
            if d.path.is_empty() {
                page_local = Some(local);
            } else {
                locals.push((d.path.clone(), local));
            }
        }
        self.find_local = page_local;
        self.subframes.set_finds(&locals)
    }

    /// Starts a find (replacing any); the first match at or below `scroll_y` becomes active.
    pub(crate) fn start_find(&mut self, query: &str, options: FindOptions, scroll_y: f32) {
        let (spots, docs) = self.find_documents(query, options);
        let active = if spots.is_empty() {
            None
        } else {
            Some(self.first_match_from(&docs, &spots, scroll_y))
        };
        self.set_find_documents(&docs, &spots, active);
        self.find = Some(FindState {
            query: query.to_owned(),
            options,
            spots,
            active,
        });
    }

    /// Recomputes the matches after a relayout (see the module documentation).
    pub(crate) fn refresh_find(&mut self) {
        let Some(old) = self.find.as_ref() else {
            return;
        };
        let (spots, docs) = self.find_documents(&old.query, old.options);
        let active = match (old.active, spots.len()) {
            (_, 0) => None,
            (Some(a), n) => Some(a.min(n - 1)),
            (None, _) => Some(0),
        };
        self.set_find_documents(&docs, &spots, active);
        if let Some(f) = self.find.as_mut() {
            f.spots = spots;
            f.active = active;
        }
    }

    /// Ends the find: the page's and every frame's matches and marks go away.
    pub(crate) fn stop_finding(&mut self) {
        self.find = None;
        self.find_local = None;
        self.subframes.set_finds(&[]);
    }

    /// Makes the active match of the find the active one of its document (and every other
    /// match inactive), so that the highlights follow it. Returns whether a frame's marks
    /// changed.
    pub(crate) fn apply_find_active(&mut self) -> bool {
        let Some(f) = self.find.as_ref() else {
            return false;
        };
        let spot = f.active.and_then(|a| f.spots.get(a));
        let page = spot.filter(|s| s.path.is_empty()).map(|s| s.index);
        let mut changed = false;
        if let Some(local) = self.find_local.as_mut()
            && local.active != page
        {
            local.active = page;
            changed = true;
        }
        let frame = spot.map(|s| (s.path.clone(), s.index));
        changed | self.subframes.set_find_active(frame.as_ref())
    }

    pub(crate) fn find_result(&self) -> FindResult {
        self.find
            .as_ref()
            .map_or(FindResult::default(), |f| FindResult {
                matches: f.spots.len(),
                active: f.active,
            })
    }

    /// Moves the active match by `step` (+1 or -1) with wrap-around.
    pub(crate) fn find_step(&mut self, step: isize) {
        let Some(f) = self.find.as_mut() else {
            return;
        };
        let n = f.spots.len();
        if n == 0 {
            return;
        }
        let cur = f.active.unwrap_or(if step > 0 { n - 1 } else { 0 });
        f.active = Some((cur as isize + step).rem_euclid(n as isize) as usize);
    }

    /// Index of the first spot (in tree order) whose match's first line starts at or below
    /// `scroll_y` in the page's document px (see the module documentation); 0 when none does.
    fn first_match_from(&self, docs: &[DocMatches], spots: &[Spot], scroll_y: f32) -> usize {
        if scroll_y <= 0.0 {
            return 0;
        }
        // The border box of the outermost `<iframe>` of each frame (see `FrameSet::page_y`).
        let outer: NodeSet = docs
            .iter()
            .filter_map(|d| d.path.first().copied())
            .collect();
        let boxes = self.element_rects(&outer);
        // The line y of each spot's match in its document's painted layout.
        let mut lines: Vec<Option<f32>> = vec![None; spots.len()];
        for d in docs {
            let stops: Vec<(usize, NodeId, usize)> = spots
                .iter()
                .enumerate()
                .filter(|(_, s)| s.path == d.path)
                .filter_map(|(k, s)| {
                    let p = d.matches.get(s.index)?.first()?;
                    Some((k, p.node, p.start))
                })
                .collect();
            if stops.is_empty() {
                continue;
            }
            let found = if d.path.is_empty() {
                Some(self.with_paint_tree(scroll_y, |tree| {
                    line_ys(&self.document, &self.styles, tree, &stops)
                }))
            } else {
                self.subframes
                    .frame_at(&d.path)
                    .map(|frame| frame.line_ys(&stops))
            };
            if let Some(found) = found {
                for (&(k, _, _), y) in stops.iter().zip(found) {
                    lines[k] = y;
                }
            }
        }
        for (k, s) in spots.iter().enumerate() {
            let Some(y) = lines[k] else {
                continue;
            };
            let y = if s.path.is_empty() {
                Some(y)
            } else {
                boxes
                    .get(&s.path[0])
                    .copied()
                    .and_then(|rect| self.subframes.page_y(&s.path, rect, y))
            };
            if y.is_some_and(|y| y >= scroll_y) {
                return k;
            }
        }
        0
    }

    /// The document of the active match (its iframes from the page down, empty for the page),
    /// its text node and box (unscrolled layout coordinates).
    fn active_target(&self) -> Option<(Vec<NodeId>, NodeId, Rect)> {
        let f = self.find.as_ref()?;
        let spot = f.spots.get(f.active?)?;
        if spot.path.is_empty() {
            let local = self.find_local.as_ref()?;
            let (node, rect) = target(&self.document, &self.styles, &self.layout, local)?;
            return Some((Vec::new(), node, rect));
        }
        let frame = self.subframes.frame_at(&spot.path)?;
        let (node, rect) = frame.find_target()?;
        Some((spot.path.clone(), node, rect))
    }

    /// Sets (or clears) the find marks of the layout; called before every display-list build.
    pub(crate) fn apply_find_marks(&mut self) {
        if self.find_local.is_none() && !self.find_marked {
            return;
        }
        let marks = self.find_local.as_ref().map_or_else(Vec::new, |local| {
            compute_marks(&self.document, &self.styles, &self.layout, local)
        });
        self.find_marked = marks.iter().any(|m| !m.is_empty());
        apply_marks(&mut self.layout, &marks);
    }
}

/// The line y, in `tree`, of the start `(node, start)` of each entry of `stops` (`(key, node,
/// start)`); `None` when a start is not in a fragment of its node.
pub(crate) fn line_ys(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &LayoutTree,
    stops: &[(usize, NodeId, usize)],
) -> Vec<Option<f32>> {
    let runs = collect_runs(doc, styles, tree);
    let mut by_node: NodeMap<Vec<usize>> = Default::default();
    for (i, r) in runs.iter().enumerate() {
        if r.len > 0 {
            by_node.entry(r.node).or_default().push(i);
        }
    }
    stops
        .iter()
        .map(|&(_, node, start)| {
            by_node
                .get(&node)
                .and_then(|v| {
                    v.iter().find(|&&i| {
                        let r = &runs[i];
                        start >= r.start && start < r.start + r.len
                    })
                })
                .map(|&i| runs[i].line.y)
        })
        .collect()
}

/// The text node and box (unscrolled layout coordinates) of the start of the active match of
/// `local`.
pub(crate) fn target(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    layout: &LayoutTree,
    local: &LocalFind,
) -> Option<(NodeId, Rect)> {
    place(doc, styles, layout, local.matches.get(local.active?)?)
}

/// The text node and box (unscrolled layout coordinates) of the start of `found`.
pub(crate) fn place(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    layout: &LayoutTree,
    found: &Match,
) -> Option<(NodeId, Rect)> {
    let p = *found.first()?;
    let runs = collect_runs(doc, styles, layout);
    let r = runs
        .iter()
        .find(|r| r.node == p.node && p.start >= r.start && p.start < r.start + r.len)?;
    let bx = boundaries(r.frag);
    let last = bx.len() - 1;
    let a = (p.start - r.start).min(last);
    let b = (p.end.min(r.start + r.len) - r.start).min(last);
    let (x0, x1) = (bx[a].min(bx[b]), bx[a].max(bx[b]));
    Some((
        p.node,
        Rect {
            x: r.origin_x + x0,
            y: r.line.y,
            width: x1 - x0,
            height: r.line.height,
        },
    ))
}

/// The find marks of `layout`: one list per text fragment of `collect_runs`, the active match
/// with the active colour.
pub(crate) fn compute_marks(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    layout: &LayoutTree,
    local: &LocalFind,
) -> Vec<Vec<TextSelection>> {
    if local.matches.is_empty() {
        return Vec::new();
    }
    let mut per_node: NodeMap<Vec<(usize, usize, bool)>> = Default::default();
    for (i, m) in local.matches.iter().enumerate() {
        for p in m {
            per_node
                .entry(p.node)
                .or_default()
                .push((p.start, p.end, local.active == Some(i)));
        }
    }
    collect_runs(doc, styles, layout)
        .iter()
        .map(|r| {
            let Some(list) = per_node.get(&r.node).filter(|_| r.len > 0) else {
                return Vec::new();
            };
            let mut bx: Option<Vec<f32>> = None;
            let mut out = Vec::new();
            for &(s, e, active) in list {
                let a = s.max(r.start) - r.start;
                let b = e.min(r.start + r.len).saturating_sub(r.start);
                if a >= b {
                    continue;
                }
                let bx = bx.get_or_insert_with(|| boundaries(r.frag));
                let last = bx.len() - 1;
                let (p, q) = (bx[a.min(last)], bx[b.min(last)]);
                out.push(TextSelection {
                    shadows: None,
                    start: p.min(q),
                    end: p.max(q),
                    background: if active {
                        ACTIVE_BACKGROUND
                    } else {
                        MATCH_BACKGROUND
                    },
                    color: None,
                });
            }
            out.sort_by(|x, y| x.start.total_cmp(&y.start));
            out
        })
        .collect()
}

/// Sets (or clears) the find marks of `layout` from `marks`.
pub(crate) fn apply_marks(layout: &mut LayoutTree, marks: &[Vec<TextSelection>]) {
    fn apply(b: &mut lode_layout::LayoutBox, marks: &[Vec<TextSelection>], next: &mut usize) {
        // Lines without a change are left alone: a write would copy lines shared with the
        // layout cache.
        let mut i = *next;
        let same = b.lines.iter().all(|l| {
            l.atomics.is_empty()
                && l.fragments.iter().all(|f| {
                    i += 1;
                    f.find.as_slice() == marks.get(i - 1).map_or(&[][..], Vec::as_slice)
                })
        });
        if same {
            *next = i;
        } else {
            apply_lines(b, marks, next);
        }
        for c in &mut b.children {
            apply(c, marks, next);
        }
    }
    fn apply_lines(b: &mut lode_layout::LayoutBox, marks: &[Vec<TextSelection>], next: &mut usize) {
        for line in &mut b.lines {
            for f in &mut line.fragments {
                f.find = marks.get(*next).cloned().unwrap_or_default();
                *next += 1;
            }
            for a in &mut line.atomics {
                apply(&mut a.layout, marks, next);
            }
        }
    }
    let mut next = 0;
    if let Some(root) = layout.root.as_mut() {
        apply(root, marks, &mut next);
    }
}

impl View {
    /// Finds `query` in the rendered text of the document and highlights every match (see the
    /// `find` module documentation for what is searched and the limits). The first match at or
    /// below the top of the viewport becomes the active one and is scrolled into view. An empty
    /// query, a query over [`MAX_QUERY_CHARS`] chars or a document without a match gives no
    /// matches (and no highlight). Replaces a find in progress.
    pub fn find(&mut self, query: &str, options: FindOptions) -> FindResult {
        let scroll_y = self.scroll_y;
        let Some(page) = self.page.as_mut() else {
            return FindResult::default();
        };
        page.start_find(query, options, scroll_y);
        self.find_changed()
    }

    /// Current find counts, including changes after relayout. Returns
    /// `None` if no search is active, including after a document change.
    pub fn current_find(&self) -> Option<FindResult> {
        let page = self.page.as_ref()?;
        page.find.as_ref().map(|_| page.find_result())
    }

    /// Select a match by its zero-based index in document order. An
    /// invalid index leaves the highlights and scroll position unchanged.
    pub fn find_at(&mut self, index: usize) -> Option<FindResult> {
        let page = self.page.as_mut()?;
        let state = page.find.as_mut()?;
        state.spots.get(index)?;
        state.active = Some(index);
        page.apply_find_active();
        Some(self.find_changed())
    }

    /// Makes the next match active (the first one after the last), scrolls it into view.
    /// Without a find in progress, or without matches, nothing happens.
    pub fn find_next(&mut self) -> FindResult {
        self.find_stepped(1)
    }

    /// Makes the previous match active (the last one before the first), scrolls it into view.
    pub fn find_previous(&mut self) -> FindResult {
        self.find_stepped(-1)
    }

    /// Ends the find: the highlights go away and the matches are forgotten. The selection and
    /// the scroll position are not touched.
    pub fn stop_finding(&mut self) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if page.find.is_none() {
            return;
        }
        page.stop_finding();
        self.offsets_changed();
    }

    fn find_stepped(&mut self, step: isize) -> FindResult {
        let Some(page) = self.page.as_mut() else {
            return FindResult::default();
        };
        if page.find.is_none() {
            return FindResult::default();
        }
        page.find_step(step);
        page.apply_find_active();
        self.find_changed()
    }

    /// Scrolls the active match into view, repaints and reports the state.
    fn find_changed(&mut self) -> FindResult {
        let target = self.page.as_ref().and_then(|p| p.active_target());
        if let Some((path, node, rect)) = target
            && let Some(at) = self.reveal_match(&path, node, rect)
        {
            let port = self.viewport.css_size().height;
            if at.y < self.scroll_y || at.y + at.height > self.scroll_y + port {
                self.scroll_page_by(at.y + at.height / 2.0 - port / 2.0 - self.scroll_y);
            }
        }
        self.offsets_changed();
        self.page
            .as_ref()
            .map_or(FindResult::default(), |p| p.find_result())
    }

    /// Brings a match into view: through its document's scroll containers and its own scroll,
    /// then through each enclosing frame's (see `View::reveal_stop`). Returns its rect in the
    /// page's document px (the page's scroll is not applied), `None` when the frame is gone.
    pub(crate) fn reveal_match(
        &mut self,
        path: &[NodeId],
        node: NodeId,
        rect: Rect,
    ) -> Option<Rect> {
        if path.is_empty() {
            return Some(self.reveal_in_containers(node, rect, false));
        }
        let outer = path[0];
        let found = {
            let page = self.page.as_mut()?;
            if !page.subframes.reveal(path, node, rect) {
                return None;
            }
            page.element_rects(&FromIterator::from_iter([outer]))
                .get(&outer)
                .copied()
                .map(|rect| page.subframes.content_rect(outer, rect))
        };
        // The frame's own scroll may have changed even when the iframe has no area.
        self.invalidate_frame();
        let rect = found?;
        Some(self.reveal_in_containers(outer, rect, false))
    }
}

/// The cells of a block that has only `s`, all of it in `node`.
#[cfg(test)]
pub(crate) fn cells_of(node: NodeId, s: &str, options: FindOptions) -> Vec<Cell> {
    s.chars()
        .enumerate()
        .map(|(i, c)| Cell {
            ch: fold(c, options),
            node,
            off: i as u32,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node() -> NodeId {
        lode_dom::Document::new().create_text("x")
    }

    fn cells(s: &str, opts: FindOptions) -> Vec<Cell> {
        cells_of(node(), s, opts)
    }

    fn find(hay: &str, q: &str, opts: FindOptions) -> Vec<(usize, usize)> {
        let needle = normalize_query(q, opts);
        search(&cells(hay, opts), &needle, opts, MAX_MATCHES)
    }

    #[test]
    fn accent_folding_keeps_the_source_offsets() {
        let o = FindOptions {
            ignore_accents: true,
            ..Default::default()
        };
        assert_eq!(find("Å A\u{30a} a", "á", o), vec![(0, 1), (2, 4), (5, 6)]);
        assert_eq!(
            find("Cafe\u{301} café cÅfe", "CAFE", o),
            vec![(0, 5), (6, 10), (11, 15)]
        );
        assert_eq!(find("가각", "가", o), vec![(0, 1)]);
        assert_eq!(find("가각", "ᄀ", o), vec![]);
        assert_eq!(find("Ø Ł ß", "o l ss", o), vec![]);
        assert!(find("A\u{301}", "\u{301}", o).is_empty());
        assert_eq!(find("ññn\u{301}", "n", o), vec![(0, 1), (1, 2), (2, 4)]);
        let whole = FindOptions {
            whole_word: true,
            ..o
        };
        assert_eq!(find("e\u{301}cole e\u{301}", "e", whole), vec![(7, 9)]);
        assert_eq!(find("e\u{301}cole", "cole", whole), vec![]);
        assert_eq!(
            find(
                "E\u{301} é",
                "e",
                FindOptions {
                    case_sensitive: true,
                    ..o
                }
            ),
            vec![(3, 4)]
        );
    }

    #[test]
    fn case_folding_is_simple_lowercase() {
        let o = FindOptions::default();
        assert_eq!(find("Hello HELLO", "hello", o), vec![(0, 5), (6, 11)]);
        assert_eq!(find("Straße", "STRASSE", o), vec![]);
        assert_eq!(find("ÉCOLE", "école", o), vec![(0, 5)]);
        assert_eq!(find("école", "ecole", o), vec![]);
        let cs = FindOptions {
            case_sensitive: true,
            ..FindOptions::default()
        };
        assert_eq!(find("Hello HELLO", "Hello", cs), vec![(0, 5)]);
    }

    #[test]
    fn matches_do_not_overlap() {
        let o = FindOptions::default();
        assert_eq!(find("aaaaa", "aa", o), vec![(0, 2), (2, 4)]);
        assert_eq!(find("abababa", "aba", o), vec![(0, 3), (4, 7)]);
    }

    #[test]
    fn whole_word_checks_neighbours() {
        let o = FindOptions {
            whole_word: true,
            ..FindOptions::default()
        };
        assert_eq!(
            find("cat concat cat_ cat.", "cat", o),
            vec![(0, 3), (16, 19)]
        );
        // A rejected candidate does not hide an overlapping accepted one.
        assert_eq!(find("aab aa", "aa", o), vec![(4, 6)]);
    }

    #[test]
    fn whitespace_in_query_collapses() {
        let o = FindOptions::default();
        assert_eq!(find("a b\u{a0}c", "a  b c", o), vec![(0, 5)]);
        assert!(normalize_query("", FindOptions::default()).is_empty());
    }

    #[test]
    fn long_queries_find_nothing_and_matches_are_capped() {
        let q = "a".repeat(MAX_QUERY_CHARS + 1);
        assert!(normalize_query(&q, FindOptions::default()).is_empty());
        assert_eq!(
            normalize_query(&q[1..], FindOptions::default()).len(),
            MAX_QUERY_CHARS
        );
        let hay = "a".repeat(MAX_MATCHES * 3);
        assert_eq!(find(&hay, "a", FindOptions::default()).len(), MAX_MATCHES);
    }

    #[test]
    fn pieces_group_by_node_and_skip_virtual_spaces() {
        let mut doc = lode_dom::Document::new();
        let a = doc.create_text("x");
        let b = doc.create_text("y");
        let cell = |ch, node, off| Cell { ch, node, off };
        let c = vec![
            cell('a', a, 3),
            cell('b', a, 4),
            cell(' ', a, VIRTUAL),
            cell('c', b, 0),
        ];
        let p = pieces(&c);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].node, p[0].start, p[0].end), (a, 3, 5));
        assert_eq!((p[1].node, p[1].start, p[1].end), (b, 0, 1));
    }
}
