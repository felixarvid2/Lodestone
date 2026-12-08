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
//!   content, list markers, replaced elements and the values of form fields are not searched.
//! - **Comparison**: every white space char (including U+00A0 and a newline of preformatted
//!   text) counts as a plain space, and a run of white space in the *query* is one space. Case
//!   folding (unless [`FindOptions::case_sensitive`]) is the simple one-to-one Unicode
//!   lowercase mapping: a char whose lowercase form is several chars (`İ`) is left as it is, and
//!   no diacritics are folded (`e` does not match `é`). Matches do not overlap: the search goes
//!   on after the end of a match. With [`FindOptions::whole_word`], the chars next to the match
//!   must not be alphanumeric or `_` (the edge of the text, a space or a block boundary are
//!   fine).
//! - **Caps**: [`MAX_MATCHES`] matches are counted and highlighted (the search stops there);
//!   a query longer than [`MAX_QUERY_CHARS`] chars finds nothing; at most [`MAX_CELLS`] chars of
//!   the document are searched (the rest of a very long document is ignored). The work is linear
//!   in the searched text.
//! - **Highlight**: every match is painted behind its glyphs with [`MATCH_BACKGROUND`] (yellow),
//!   the active one with [`ACTIVE_BACKGROUND`] (orange), through `TextFragment::find` marks the
//!   painter draws below the selection highlight, so both coexist.
//! - **Navigation**: the first [`View::find`] activates the first match whose line starts at or
//!   below the top of the viewport (the first match of the document when there is none),
//!   [`View::find_next`] and [`View::find_previous`] cycle with wrap-around. The active match is
//!   scrolled into view through its scroll containers and then the page (centred vertically when
//!   it was outside the viewport; nothing moves when it is already visible). "At or below the
//!   viewport top" is measured in the painted (scrolled) layout.
//! - **Lifetime**: the matches are recomputed after every relayout (resize, DOM mutation,
//!   stylesheet load); the active index is kept when it still exists, else it is the last
//!   match. A navigation to a new document drops the find; [`View::stop_finding`] clears it.
//!
//! - **Frames** (see the `frames` module): the page's and every frame's rendered text is
//!   searched, in document tree order (a frame's text sits at its `<iframe>`); a match never
//!   spans a frame boundary. Every frame highlights its own matches and the active match is
//!   revealed through the frame's scroll containers and its own scroll, then the page's around
//!   the outermost `<iframe>`. The matches of a frame whose document changes are recomputed
//!   with the page's after a page relayout; a frame resized on its own keeps its matches.
//!
//! Not supported: regular expressions, diacritic-insensitive matching, find inside form field
//! values, find across blocks, and a find prompt in the shell (it has no text input).

use std::collections::HashMap;

use lode_css::Color;
use lode_dom::NodeId;
use lode_layout::TextSelection;

use crate::selection::{boundaries, collect_runs};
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
    pub(crate) node: NodeId,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

pub(crate) type Match = Vec<Piece>;

/// Which match of the find a target names: the page's (`i` into its matches) or a frame's
/// (`fi` into the frames list, `j` into that frame's matches).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FindTarget {
    Page(usize),
    Frame(usize, usize),
}

/// The find state of one frame's document (owned by the page's find).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LocalFind {
    query: String,
    options: FindOptions,
    pub(crate) matches: Vec<Match>,
    /// Index (from 0) of the active match there.
    pub(crate) active: Option<usize>,
}

/// The page's find state, including the frames in tree order.
pub(crate) struct FindState {
    query: String,
    options: FindOptions,
    matches: Vec<Match>,
    /// Each frame's matches, in document tree order (a frame's at its `<iframe>`), with the
    /// iframes from the page down to it and the document order key prefix of the frame.
    frames: Vec<(Vec<NodeId>, Vec<Match>, Vec<usize>)>,
    /// Every match in tree order across the page and the frames.
    order: Vec<FindTarget>,
    /// Index into `order`.
    active: Option<usize>,
}

impl FindState {
    /// The text nodes the matches are in (the engine keeps them alive, see `View::collect_garbage`).
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.matches
            .iter()
            .chain(self.frames.iter().flat_map(|(_, f, _)| f.iter()))
            .flatten()
            .map(|p| p.node)
    }

    fn target(&self, i: usize) -> Option<FindTarget> {
        self.order.get(i).copied()
    }

    /// Whether the active match is `target`.
    fn is_active(&self, target: FindTarget) -> bool {
        self.active.and_then(|a| self.order.get(a)) == Some(&target)
    }
}

/// One searched char: the (comparison form of the) char and where it came from; `off` is
/// `VIRTUAL` for the space that stands for a soft wrap.
#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    node: NodeId,
    off: u32,
}

const VIRTUAL: u32 = u32::MAX;

fn fold(c: char, case_sensitive: bool) -> char {
    if c.is_whitespace() {
        return ' ';
    }
    if case_sensitive {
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
fn normalize_query(query: &str, case_sensitive: bool) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for c in query.chars() {
        let c = fold(c, case_sensitive);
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

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Matches of `needle` in `text` (KMP: linear, non-overlapping), at most `room`, as index ranges.
fn search(text: &[Cell], needle: &[char], whole_word: bool, room: usize) -> Vec<(usize, usize)> {
    let m = needle.len();
    let mut out = Vec::new();
    if m == 0 || text.len() < m || room == 0 {
        return out;
    }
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
    for (i, cell) in text.iter().enumerate() {
        while k > 0 && cell.ch != needle[k] {
            k = fail[k - 1];
        }
        if cell.ch == needle[k] {
            k += 1;
        }
        if k == m {
            let start = i + 1 - m;
            let ok = !whole_word
                || ((start == 0 || !is_word(text[start - 1].ch))
                    && text.get(i + 1).is_none_or(|c| !is_word(c.ch)));
            if ok {
                out.push((start, i + 1));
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
fn pieces(cells: &[Cell]) -> Match {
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

/// All matches of `query` in the rendered text of one document, in layout order.
pub(crate) fn find_matches_in(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    layout: &lode_layout::LayoutTree,
    query: &str,
    options: FindOptions,
) -> Vec<Match> {
    let needle = normalize_query(query, options.case_sensitive);
    if needle.is_empty() {
        return Vec::new();
    }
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
            entry.1.push(Cell {
                ch: ' ',
                node: last.node,
                off: VIRTUAL,
            });
        }
        entry.2 = r.line_no;
        for (k, c) in text.chars().enumerate() {
            entry.1.push(Cell {
                ch: fold(c, options.case_sensitive),
                node: r.node,
                off: (r.start + k).min(VIRTUAL as usize - 1) as u32,
            });
        }
        total += r.len;
    }
    done.extend(open.into_values().map(|(k, c, _)| (k, c)));
    done.sort_by_key(|(k, _)| *k);
    let mut out: Vec<Match> = Vec::new();
    for (_, cells) in &done {
        let room = MAX_MATCHES - out.len();
        for (a, b) in search(cells, &needle, options.whole_word, room) {
            out.push(pieces(&cells[a..b]));
        }
        if out.len() >= MAX_MATCHES {
            break;
        }
    }
    out
}

/// Sets the find marks of every fragment of `layout` from `marks` (by the order of
/// [`collect_runs`]); an empty `marks` clears them all.
pub(crate) fn apply_marks(layout: &mut lode_layout::LayoutTree, marks: &[Vec<TextSelection>]) {
    fn apply(b: &mut lode_layout::LayoutBox, marks: &[Vec<TextSelection>], next: &mut usize) {
        for line in &mut b.lines {
            for f in &mut line.fragments {
                f.find = marks.get(*next).cloned().unwrap_or_default();
                *next += 1;
            }
            for a in &mut line.atomics {
                apply(&mut a.layout, marks, next);
            }
        }
        for c in &mut b.children {
            apply(c, marks, next);
        }
    }
    let mut next = 0;
    if let Some(root) = layout.root.as_mut() {
        apply(root, marks, &mut next);
    }
}

/// The document order index of every node (the root is 0).
pub(crate) fn document_index(doc: &lode_dom::Document) -> HashMap<NodeId, usize> {
    doc.descendants(doc.root())
        .enumerate()
        .map(|(i, n)| (n, i))
        .collect()
}

/// The index of the node of the match's first piece, in document order (`usize::MAX` without
/// one).
fn first_index(index: &HashMap<NodeId, usize>, m: &Match) -> usize {
    m.first()
        .and_then(|p| index.get(&p.node))
        .copied()
        .unwrap_or(usize::MAX)
}

/// Most matches whose position is looked up to choose the first one below the viewport top
/// (a frame match costs a walk of that frame, so this bounds the work).
const MAX_POSITION_LOOKUPS: usize = 128;

impl Page {
    fn new_find_state(&self, query: &str, options: FindOptions) -> FindState {
        let mut st = FindState {
            query: query.to_owned(),
            options,
            matches: Vec::new(),
            frames: Vec::new(),
            order: Vec::new(),
            active: None,
        };
        if normalize_query(query, options.case_sensitive).is_empty() {
            return st;
        }
        st.matches = find_matches_in(&self.document, &self.styles, &self.layout, query, options);
        let index = document_index(&self.document);
        let mut raw: Vec<(Vec<NodeId>, Vec<Match>, Vec<usize>)> = Vec::new();
        let mut path = Vec::new();
        let mut prefix = Vec::new();
        for n in self.document.descendants(self.document.root()) {
            if let Some(frame) = self.subframes.doc(n) {
                path.push(n);
                prefix.push(index.get(&n).copied().unwrap_or(usize::MAX));
                frame.collect_find(query, options, &mut path, &mut prefix, &mut raw);
                prefix.pop();
                path.pop();
            }
        }
        st.frames = raw;
        let mut entries: Vec<(Vec<usize>, FindTarget)> = Vec::new();
        for (i, m) in st.matches.iter().enumerate() {
            entries.push((vec![first_index(&index, m)], FindTarget::Page(i)));
        }
        for (fi, (_, ms, key)) in st.frames.iter().enumerate() {
            for (j, _) in ms.iter().enumerate() {
                let mut k = key.clone();
                k.push(j);
                entries.push((k, FindTarget::Frame(fi, j)));
            }
        }
        if st.frames.is_empty() {
            st.order = (0..st.matches.len()).map(FindTarget::Page).collect();
        } else {
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            st.order = entries.into_iter().map(|(_, t)| t).collect();
        }
        st
    }

    /// Starts a find (replacing any); the first match at or below `scroll_y` becomes active.
    pub(crate) fn start_find(&mut self, query: &str, options: FindOptions, scroll_y: f32) {
        let mut st = self.new_find_state(query, options);
        if !st.order.is_empty() {
            st.active = Some(self.first_match_from(&st, scroll_y));
        }
        self.find = Some(st);
    }

    /// Recomputes the matches after a relayout (see the module documentation).
    pub(crate) fn refresh_find(&mut self) {
        let Some(old) = self.find.as_ref() else {
            return;
        };
        let (query, options, active) = (old.query.clone(), old.options, old.active);
        let mut st = self.new_find_state(&query, options);
        st.active = match (active, st.order.len()) {
            (_, 0) => None,
            (Some(a), n) => Some(a.min(n - 1)),
            (None, _) => Some(0),
        };
        self.find = Some(st);
    }

    pub(crate) fn find_result(&self) -> FindResult {
        self.find
            .as_ref()
            .map_or(FindResult::default(), |f| FindResult {
                matches: f.order.len(),
                active: f.active,
            })
    }

    /// Moves the active match by `step` (+1 or -1) with wrap-around.
    pub(crate) fn find_step(&mut self, step: isize) {
        let Some(f) = self.find.as_mut() else {
            return;
        };
        let n = f.order.len();
        if n == 0 {
            return;
        }
        let cur = f.active.unwrap_or(if step > 0 { n - 1 } else { 0 });
        f.active = Some((cur as isize + step).rem_euclid(n as isize) as usize);
    }

    /// Index of the first match (in tree order) whose top is at or below `scroll_y` in the
    /// painted layout; 0 when none is.
    fn first_match_from(&self, st: &FindState, scroll_y: f32) -> usize {
        if scroll_y <= 0.0 {
            return 0;
        }
        // One walk of the painted page layout gives every page match's line (a soft wrap
        // moves a match down, which is what choosing the first one below the top means).
        let mut by_node: HashMap<NodeId, Vec<(usize, usize, f32)>> = HashMap::new();
        self.with_paint_tree(scroll_y, |tree| {
            for r in collect_runs(&self.document, &self.styles, tree) {
                by_node
                    .entry(r.node)
                    .or_default()
                    .push((r.start, r.start + r.len, r.line.y));
            }
        });
        let page_y = |m: &Match| {
            let p = m.first()?;
            let list = by_node.get(&p.node)?;
            list.iter()
                .find(|(a, b, _)| p.start >= *a && p.start < *b)
                .map(|(_, _, y)| *y)
        };
        for (i, target) in st.order.iter().enumerate().take(MAX_POSITION_LOOKUPS) {
            let y = match *target {
                FindTarget::Page(j) => page_y(&st.matches[j]),
                FindTarget::Frame(fi, j) => self.frame_match_page_y(fi, j, st, scroll_y),
            };
            if y.is_some_and(|y| y >= scroll_y) {
                return i;
            }
        }
        0
    }

    /// The page-space top of a frame match (its line in the painted page layout).
    fn frame_match_page_y(
        &self,
        fi: usize,
        j: usize,
        st: &FindState,
        scroll_y: f32,
    ) -> Option<f32> {
        let (path, ms, _) = st.frames.get(fi)?;
        let frame = self.subframes.frame_at(path)?;
        let y = frame.match_rect(*ms.get(j)?.first()?)?.y;
        let outer = *path.first()?;
        self.with_paint_tree(scroll_y, |tree| {
            let root = tree.root.as_ref()?;
            let rect = crate::keyboard::element_rects(
                &self.document,
                &std::collections::HashSet::from([outer]),
                root,
            )
            .get(&outer)
            .copied()?;
            let content = self.subframes.content_rect(outer, rect);
            let nested = if path.len() == 1 {
                y
            } else {
                frame.page_y_of(&path[1..], y)?
            };
            Some(content.y + nested - frame.scroll_y())
        })
    }

    /// The start of the active match: the iframes from the page down to its document (empty
    /// for the page), its text node and box (unscrolled layout coordinates).
    pub(crate) fn active_match(&self) -> Option<ActiveMatch> {
        let f = self.find.as_ref()?;
        match f.target(f.active?)? {
            FindTarget::Page(i) => {
                let p = *f.matches.get(i)?.first()?;
                let rect = piece_rect(&self.document, &self.styles, &self.layout, p)?;
                Some(ActiveMatch {
                    path: Vec::new(),
                    node: p.node,
                    rect,
                })
            }
            FindTarget::Frame(fi, j) => {
                let (path, ms, _) = f.frames.get(fi)?;
                let p = *ms.get(j)?.first()?;
                let rect = self.subframes.frame_at(path)?.match_rect(p)?;
                Some(ActiveMatch {
                    path: path.clone(),
                    node: p.node,
                    rect,
                })
            }
        }
    }

    /// Sets (or clears) the find marks of the page and of the frames; called before every
    /// display-list build.
    pub(crate) fn apply_find_marks(&mut self) {
        if self.find.is_none() && !self.find_marked && !self.subframes.find_marked() {
            return;
        }
        let mut per_node: HashMap<NodeId, Vec<(usize, usize, bool)>> = HashMap::new();
        if let Some(f) = &self.find {
            for (i, m) in f.matches.iter().enumerate() {
                for p in m {
                    per_node.entry(p.node).or_default().push((
                        p.start,
                        p.end,
                        f.is_active(FindTarget::Page(i)),
                    ));
                }
            }
        }
        let marks: Vec<Vec<TextSelection>> = if per_node.is_empty() {
            Vec::new()
        } else {
            collect_runs(&self.document, &self.styles, &self.layout)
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
        };
        self.find_marked = marks.iter().any(|m| !m.is_empty());
        apply_marks(&mut self.layout, &marks);
        // A frame's document highlights its share of the matches.
        let states: Vec<(Vec<NodeId>, LocalFind)> = match &self.find {
            Some(f) => f
                .frames
                .iter()
                .enumerate()
                .filter(|(_, (_, m, _))| !m.is_empty())
                .map(|(fi, (path, m, _))| {
                    let active = (0..m.len()).find(|&j| f.is_active(FindTarget::Frame(fi, j)));
                    let state = LocalFind {
                        query: f.query.clone(),
                        options: f.options,
                        matches: m.clone(),
                        active,
                    };
                    (path.clone(), state)
                })
                .collect(),
            None => Vec::new(),
        };
        let mut set = std::mem::take(&mut self.subframes);
        set.set_find(&states);
        self.subframes = set;
    }
}

/// The text node and box (unscrolled layout coordinates) of one piece.
pub(crate) fn piece_rect(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    layout: &lode_layout::LayoutTree,
    p: Piece,
) -> Option<lode_layout::Rect> {
    let runs = collect_runs(doc, styles, layout);
    let r = runs
        .iter()
        .find(|r| r.node == p.node && p.start >= r.start && p.start < r.start + r.len)?;
    let bx = boundaries(r.frag);
    let last = bx.len() - 1;
    let a = (p.start - r.start).min(last);
    let b = (p.end.min(r.start + r.len) - r.start).min(last);
    let (x0, x1) = (bx[a].min(bx[b]), bx[a].max(bx[b]));
    Some(lode_layout::Rect {
        x: r.origin_x + x0,
        y: r.line.y,
        width: x1 - x0,
        height: r.line.height,
    })
}

/// The start of the active match (see [`Page::active_match`]).
pub(crate) struct ActiveMatch {
    pub(crate) path: Vec<NodeId>,
    pub(crate) node: NodeId,
    pub(crate) rect: lode_layout::Rect,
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
        if page.find.take().is_some() {
            self.offsets_changed();
        }
    }

    fn find_stepped(&mut self, step: isize) -> FindResult {
        let Some(page) = self.page.as_mut() else {
            return FindResult::default();
        };
        if page.find.is_none() {
            return FindResult::default();
        }
        page.find_step(step);
        self.find_changed()
    }

    /// Scrolls the active match into view, repaints and reports the state.
    fn find_changed(&mut self) -> FindResult {
        let target = self.page.as_ref().and_then(Page::active_match);
        if let Some(t) = target {
            if t.path.is_empty() {
                let at = self.reveal_in_containers(t.node, t.rect, false);
                let port = self.viewport.css_size().height;
                if at.y < self.scroll_y || at.y + at.height > self.scroll_y + port {
                    self.scroll_page_by(at.y + at.height / 2.0 - port / 2.0 - self.scroll_y);
                }
            } else {
                // A frame match: its own containers and scroll, then the page around the
                // outermost `<iframe>` (as Tab focus does, see the `keyboard` module).
                let stop = crate::frames::TabStop {
                    path: t.path,
                    node: t.node,
                    rect: t.rect,
                };
                self.reveal_stop(&stop);
            }
        }
        self.offsets_changed();
        self.page
            .as_ref()
            .map_or(FindResult::default(), Page::find_result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node() -> NodeId {
        lode_dom::Document::new().create_text("x")
    }

    fn cells(s: &str, cs: bool) -> Vec<Cell> {
        let n = node();
        s.chars()
            .enumerate()
            .map(|(i, c)| Cell {
                ch: fold(c, cs),
                node: n,
                off: i as u32,
            })
            .collect()
    }

    fn find(hay: &str, q: &str, opts: FindOptions) -> Vec<(usize, usize)> {
        let needle = normalize_query(q, opts.case_sensitive);
        search(
            &cells(hay, opts.case_sensitive),
            &needle,
            opts.whole_word,
            MAX_MATCHES,
        )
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
        assert!(normalize_query("", false).is_empty());
    }

    #[test]
    fn long_queries_find_nothing_and_matches_are_capped() {
        let q = "a".repeat(MAX_QUERY_CHARS + 1);
        assert!(normalize_query(&q, false).is_empty());
        assert_eq!(normalize_query(&q[1..], false).len(), MAX_QUERY_CHARS);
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
