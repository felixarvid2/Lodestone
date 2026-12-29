//! Live DOM boundary points. Track them in the arena itself so parser, embedder
//! and script changes all use the same pre-removal and character-data steps.
//! A JS handle owns a token, never a borrow of the document. The document
//! keeps weak tokens and discards dead records on allocation or collection.
use crate::{Document, NodeId};
use std::sync::{Arc, Weak};

#[derive(Debug, Clone)]
pub struct PositionHandle(Arc<()>);
#[derive(Debug, Clone, Copy)]
pub enum Position {
    Range([(NodeId, usize); 2]),
    Iterator {
        root: NodeId,
        reference: NodeId,
        before: bool,
    },
}

#[derive(Default, Debug, Clone)]
pub(crate) struct Positions(Vec<(Weak<()>, Position)>);
impl Positions {
    pub(crate) fn held(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.0
            .iter()
            .filter(|(token, _)| token.strong_count() != 0)
            .flat_map(|(_, pos)| match *pos {
                Position::Range([a, b]) => [a.0, b.0],
                Position::Iterator {
                    root, reference, ..
                } => [root, reference],
            })
    }
}

impl Document {
    /// At most 256 of each kind per document, independent of observer logs.
    pub fn track_position(&mut self, pos: Position) -> Option<PositionHandle> {
        let entries = &mut self.positions.0;
        entries.retain(|(token, _)| token.strong_count() != 0);
        if entries
            .iter()
            .filter(|(_, p)| std::mem::discriminant(p) == std::mem::discriminant(&pos))
            .count()
            >= 256
        {
            return None;
        }
        let handle = PositionHandle(Arc::new(()));
        entries.push((Arc::downgrade(&handle.0), pos));
        Some(handle)
    }

    pub fn live_position(&mut self, handle: &PositionHandle) -> Option<&mut Position> {
        let token = Arc::downgrade(&handle.0);
        self.positions
            .0
            .iter_mut()
            .find(|(t, _)| t.ptr_eq(&token))
            .map(|(_, pos)| pos)
    }

    fn boundaries(&mut self, mut update: impl FnMut(&mut (NodeId, usize))) {
        for (_, position) in &mut self.positions.0 {
            if let Position::Range(points) = position {
                for point in points {
                    update(point)
                }
            }
        }
    }

    fn child_index(&self, node: NodeId) -> usize {
        std::iter::successors(self.node(node).prev_sibling(), |&p| {
            self.node(p).prev_sibling()
        })
        .count()
    }

    pub(crate) fn before_remove(&mut self, node: NodeId, parent: NodeId, preserve: bool) {
        if self.positions.0.is_empty() {
            return;
        }
        let mut positions = std::mem::take(&mut self.positions);
        positions.0.retain(|(token, _)| token.strong_count() != 0);
        let mut index = None;
        for (_, position) in &mut positions.0 {
            match position {
                Position::Range(points) => {
                    for point in points {
                        if !preserve && self.is_inclusive_ancestor(node, point.0) {
                            *point = (parent, *index.get_or_insert_with(|| self.child_index(node)));
                        } else if point.0 == parent
                            && point.1 > *index.get_or_insert_with(|| self.child_index(node))
                        {
                            point.1 -= 1;
                        }
                    }
                }
                Position::Iterator {
                    root,
                    reference,
                    before,
                } => {
                    if !self.is_inclusive_ancestor(node, *reference)
                        || self.is_inclusive_ancestor(node, *root)
                    {
                        continue;
                    }
                    if *before {
                        let mut cur = node;
                        let mut next = None;
                        while cur != *root {
                            if let Some(n) = self.node(cur).next_sibling() {
                                next = Some(n);
                                break;
                            }
                            let Some(p) = self.node(cur).parent() else {
                                break;
                            };
                            cur = p;
                        }
                        if let Some(n) = next {
                            *reference = n;
                            continue;
                        }
                        *before = false;
                    }
                    *reference = if let Some(mut prev) = self.node(node).prev_sibling() {
                        while let Some(last) = self.node(prev).last_child() {
                            prev = last
                        }
                        prev
                    } else {
                        parent
                    };
                }
            }
        }
        self.positions = positions;
    }

    pub(crate) fn before_insert(&mut self, parent: NodeId, reference: Option<NodeId>) {
        if self.positions.0.is_empty() {
            return;
        }
        // Appending never moves a boundary at the end.
        if let Some(child) = reference {
            let i = self.child_index(child);
            self.boundaries(|p| {
                if p.0 == parent && p.1 > i {
                    p.1 += 1
                }
            });
        }
    }

    pub(crate) fn text_changed(&mut self, node: NodeId, offset: usize, count: usize, added: usize) {
        self.boundaries(|p| {
            if p.0 == node && p.1 > offset {
                p.1 = if p.1 <= offset.saturating_add(count) {
                    offset
                } else {
                    (p.1 - count).saturating_add(added)
                };
            }
        });
    }

    /// The new sibling has been inserted, but the original text has not yet been cut.
    pub fn move_split_points(&mut self, old: NodeId, new: NodeId, at: usize) {
        if self.positions.0.is_empty() {
            return;
        }
        if let Some(parent) = self.node(old).parent() {
            let i = self.child_index(new);
            self.boundaries(|p| {
                if p.0 == old && p.1 > at {
                    *p = (new, p.1 - at)
                } else if *p == (parent, i) {
                    p.1 += 1
                }
            });
        }
    }

    /// Called by normalize before removing the merged text node.
    pub fn move_merged_points(&mut self, old: NodeId, new: NodeId, at: usize) {
        if self.positions.0.is_empty() {
            return;
        }
        let parent = self.node(old).parent();
        let i = self.child_index(old);
        self.boundaries(|p| {
            if p.0 == old {
                *p = (new, p.1 + at)
            } else if Some(p.0) == parent && p.1 == i {
                *p = (new, at)
            }
        });
    }
}

impl Document {
    /// The name of the encoding the document was read in: queries of links and the data of forms
    /// go out in it.
    pub fn charset(&self) -> &'static str {
        self.charset.unwrap_or("UTF-8")
    }
    pub fn set_charset(&mut self, name: &'static str) {
        self.charset = Some(name).filter(|n| *n != "UTF-8");
    }
    pub fn design_mode(&self) -> bool {
        self.design_mode
    }
    pub fn set_design_mode(&mut self, enabled: bool) {
        if self.design_mode != enabled {
            self.design_mode = enabled;
            self.record(crate::Mutation::DesignMode { node: self.root() });
        }
    }
    pub fn edit_host(&self, id: NodeId) -> Option<NodeId> {
        let mut host = None;
        for n in std::iter::once(id).chain(self.ancestors(id)).take(512) {
            if self.design_mode && self.is_element(n, "body") {
                host = Some(n)
            }
            let Some(v) = self.element(n).and_then(|e| e.attr("contenteditable")) else {
                continue;
            };
            if v.eq_ignore_ascii_case("false") {
                break;
            }
            if v.is_empty()
                || v.eq_ignore_ascii_case("true")
                || v.eq_ignore_ascii_case("plaintext-only")
            {
                host = Some(n)
            }
        }
        host
    }
    pub fn select_position(&mut self, handle: Option<PositionHandle>) {
        let was_editing = self.edit_range.is_some();
        self.edit_range=handle.filter(|h|matches!(self.live_position(h).copied(),Some(Position::Range([(a,_),(b,_)])) if self.edit_host(a).is_some() && self.edit_host(a)==self.edit_host(b)));
        if was_editing || self.edit_range.is_some() {
            self.record(crate::Mutation::Editing { node: self.root() })
        }
    }
    pub fn edit_range(&self) -> Option<[(NodeId, usize); 2]> {
        let token = Arc::downgrade(&self.edit_range.as_ref()?.0);
        let (_, Position::Range(points)) =
            self.positions.0.iter().find(|(t, _)| t.ptr_eq(&token))?
        else {
            return None;
        };
        Some(*points)
    }
}

#[derive(Debug, Clone)]
pub enum HighlightRange {
    Live(PositionHandle),
    Fixed([(NodeId, usize); 2]),
}

impl Document {
    pub fn replace_highlights(&mut self, marks: Vec<(Arc<str>, HighlightRange)>) {
        self.highlights = marks;
        self.record(crate::Mutation::Editing { node: self.root() });
    }
    pub fn highlight_changed(&mut self, h: &PositionHandle) {
        if self
            .highlights
            .iter()
            .any(|(_, r)| matches!(r,HighlightRange::Live(other) if Arc::ptr_eq(&other.0,&h.0)))
        {
            self.record(crate::Mutation::Editing { node: self.root() });
        }
    }
    pub fn highlights(&self) -> impl Iterator<Item = (&str, [(NodeId, usize); 2])> + '_ {
        self.highlights.iter().filter_map(|(name, r)| {
            let points = match r {
                HighlightRange::Fixed(points) => *points,
                HighlightRange::Live(handle) => {
                    let token = Arc::downgrade(&handle.0);
                    let (_, Position::Range(points)) =
                        self.positions.0.iter().find(|(t, _)| t.ptr_eq(&token))?
                    else {
                        return None;
                    };
                    *points
                }
            };
            Some((name.as_ref(), points))
        })
    }
}
