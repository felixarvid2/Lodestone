//! Where the chars of a text node are in its rendered text, and back.
//!
//! The rendered text (see the parent module) has collapsed white space, no soft hyphens, the hyphens
//! and ellipses of layout, and transformed letters. Script boundary points count the node's own
//! data. Layout does not keep where each char came from, so the two are walked side by side.

use std::collections::HashMap;

use lode_css::{StyledDocument, WhiteSpaceCollapse};
use lode_dom::{Document, NodeData, NodeId};

use super::{Run, TextPos};

const SOFT_HYPHEN: char = '\u{AD}';

/// For the chars of a run and its end: the chars of the node's data before them. Empty for a run
/// that is not of a text node, or was not asked for.
pub(crate) type Map = Vec<usize>;

/// The [`Map`] of each of `runs` (those of `only`, if given). O(text of the nodes).
pub(crate) fn maps(
    doc: &Document,
    styles: &StyledDocument,
    runs: &[Run<'_>],
    only: Option<NodeId>,
) -> Vec<Map> {
    let mut nodes = HashMap::<NodeId, Walk<'_>>::new();
    runs.iter()
        .map(|r| {
            if r.len == 0 || only.is_some_and(|n| n != r.node) {
                return Map::new();
            }
            let NodeData::Text(text) = doc.data(r.node) else {
                return Map::new();
            };
            nodes
                .entry(r.node)
                .or_insert_with(|| Walk {
                    rest: text,
                    chars: 0,
                    white: doc
                        .flat_parent(r.node)
                        .and_then(|p| styles.get(p))
                        .map_or(WhiteSpaceCollapse::Collapse, |s| s.white_space_collapse),
                })
                .run(&r.frag.text)
        })
        .collect()
}

/// The position in the rendered text of `node` for the char `offset` of its data: in the first run
/// that reaches it, else at the end of the last one.
pub(crate) fn to_rendered(
    runs: &[Run<'_>],
    maps: &[Map],
    node: NodeId,
    offset: usize,
) -> Option<TextPos> {
    let mut last = None;
    for (r, map) in runs.iter().zip(maps) {
        if r.node != node || map.is_empty() {
            continue;
        }
        let at = rendered(map, offset);
        last = Some(TextPos {
            node,
            offset: r.start + at,
        });
        if map[at] >= offset {
            break;
        }
    }
    last
}

/// The char of the data of `pos.node` at the rendered position `pos`.
pub(crate) fn to_dom(runs: &[Run<'_>], maps: &[Map], pos: TextPos) -> Option<usize> {
    runs.iter()
        .zip(maps)
        .find(|(r, _)| r.node == pos.node && (r.start..=r.start + r.len).contains(&pos.offset))
        .and_then(|(r, map)| map.get(pos.offset - r.start).copied())
}

/// The char of a run with `map` that the char `offset` of the data starts at (its length when that is
/// after the run).
pub(crate) fn rendered(map: &[usize], offset: usize) -> usize {
    map.partition_point(|&d| d < offset)
        .min(map.len().saturating_sub(1))
}

/// The walk through the data of one node.
struct Walk<'a> {
    rest: &'a str,
    /// The chars before `rest`.
    chars: usize,
    white: WhiteSpaceCollapse,
}

/// White space that can collapse (not U+00A0).
fn is_white(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{C}')
}

impl Walk<'_> {
    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    fn take(&mut self) {
        let mut c = self.rest.chars();
        if c.next().is_some() {
            self.rest = c.as_str();
            self.chars += 1;
        }
    }

    fn skip(&mut self, what: impl Fn(char) -> bool) {
        while self.peek().is_some_and(&what) {
            self.take();
        }
    }

    /// Walks over the next run of rendered text.
    fn run(&mut self, text: &str) -> Map {
        let mut map = Map::with_capacity(text.len() + 1);
        let mut end = self.chars;
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            let mut n = 1;
            if is_white(c) {
                // A forced break is not in the rendered text; a collapsed space is its first char.
                let breaks = self.white.preserves_newlines();
                self.skip(|d| d == SOFT_HYPHEN || (breaks && d == '\n'));
                map.push(self.chars);
                self.take();
                end = self.chars;
                if self.white.collapses_spaces() {
                    self.skip(is_white);
                }
            } else {
                let hyphen = matches!(c, '\u{2010}' | '-');
                self.skip(is_white);
                if !(hyphen && self.peek() == Some(SOFT_HYPHEN)) {
                    self.skip(|d| d == SOFT_HYPHEN || is_white(d));
                }
                let from = self.peek();
                if c == '\u{2026}' && from != Some(c) {
                    // The ellipsis of `text-overflow` stands before the char it hides.
                    map.push(self.chars);
                    end = self.chars;
                } else {
                    // One char can be several in capitals (`ß`).
                    let upper = from
                        .filter(|&f| f != c)
                        .map(|f| f.to_uppercase())
                        .filter(|u| u.len() > 1 && u.clone().eq(rest.chars().take(u.len())));
                    n = upper.map_or(1, |u| u.len());
                    map.extend(std::iter::repeat_n(self.chars, n));
                    self.take();
                    end = self.chars;
                }
            }
            let mut left = rest.chars();
            left.by_ref().take(n).for_each(drop);
            rest = left.as_str();
        }
        map.push(end);
        map
    }
}
