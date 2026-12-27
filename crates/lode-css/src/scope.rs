//! `@scope` evaluation during the cascade (CSS Cascade 6 §2.5, "Scoping Styles").
//!
//! An `@scope (<scope-start>) to (<scope-end>)` block makes a scope of every element that
//! matches `<scope-start>` (a *scoping root*): the root and its descendants, except the elements
//! that match `<scope-end>` with `:scope` being that root (a *scoping limit*) and their
//! descendants. The limit itself is excluded; the root never is. Without a prelude the scoping
//! root is the parent element of the `<style>` element the sheet came from, or the document
//! element for a sheet without an owner node (the spec says "the root of the containing node
//! tree"). A style rule in the block is matched against an element once per scoping root the
//! element is in scope of, nearest root first, with `:scope` set to that root; selectors without
//! `:scope` have an implicit `:scope ` descendant combinator in front (done at parse time). The
//! first root that makes the selector match gives the rule's *proximity*: the number of
//! generations or sibling-element hops between the root and the element, fewer being better, in
//! the cascade after specificity and before order of appearance. Rules outside every `@scope`
//! have infinite proximity.
//!
//! A relative selector in a scoped rule or a `@scope` prelude may start with `>`, `+` or `~`
//! after the `:scope` root. The child combinator stays in the root's subtree; the sibling
//! combinators reach the root's following element siblings, which are horizontally in scope (and
//! so are their descendants). Each sibling hop adds one to proximity.
//!
//! The walk is pre-order, so for each element the set of scoping roots in scope of it is derived
//! from its parent's and, for the first element of a following sibling chain, from its previous
//! element sibling's: the roots whose limit the element is are dropped, and the element is added
//! when it is itself a root. Only a root at the sibling's own depth crosses a sibling hop, and
//! its hop count grows by one. The sets live in a stack parallel to the cascade's ancestor path.
//! A nested `@scope` is only rooted at elements that are in scope of its enclosing one, and its
//! `<scope-start>` is relative to that enclosing root. `<scope-start>` may use `:scope` for
//! the outer context (for the outermost `@scope`: the document element).
//!
//! Work is bounded: at most [`MAX_TRACKED_SCOPES`] `@scope` blocks across all sheets are
//! tracked (the rules of the others never match), at most [`MAX_SCOPE_ROOTS`] roots per scope
//! are remembered per element (the farthest are forgotten, so an element nested deeper than
//! that in one scope never sees the outer roots), every selector test spends from the
//! cascade's [`MatchBudget`], and the root and limit tests also spend from a document-wide
//! budget of [`EVAL_BUDGET_BASE`] plus [`EVAL_BUDGET_PER_NODE`] per node; once it is spent no
//! further element becomes a root or a limit.

use std::collections::HashMap;

use lode_dom::NodeId;

use crate::Stylesheet;
use crate::selector::{
    AncestorFilter, Combinator, ElementInfo, MatchBudget, Need, Pseudo, Selector,
    compound_contains_scope, matches_scoped,
};

/// `@scope` blocks tracked across all sheets of one style computation.
pub(crate) const MAX_TRACKED_SCOPES: usize = 256;
/// Scoping roots remembered per scope and element (the nearest ones).
pub(crate) const MAX_SCOPE_ROOTS: usize = 8;

/// One remembered scoping root: its node, the path depth of the element it is rooted at, and
/// the number of sibling-element hops taken past its subtree.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScopeRoot {
    pub(crate) node: NodeId,
    depth: u32,
    hops: u32,
}

impl ScopeRoot {
    /// Generational hops from this root's path depth to an element at `depth`, plus the sibling
    /// hops taken to reach a following sibling's subtree.
    pub(crate) fn proximity(&self, depth: u32) -> u32 {
        depth.saturating_sub(self.depth).saturating_add(self.hops)
    }
}
const EVAL_BUDGET_BASE: u64 = 1 << 16;
const EVAL_BUDGET_PER_NODE: u64 = 64;

/// Whether an incremental restyle sees the scope roots and limits that a full one sees: they are
/// told by the element itself or by what a selector says about it anywhere (optionally relative
/// to a remembered root). The tests both spend
/// are counted from one full restyle to the next (`IncState::scope_tests`), so that a full one
/// at any time has the budget for all of its own.
pub(crate) fn incremental(sheets: &[&Stylesheet]) -> bool {
    use crate::selector::{Combinator, Compound, Pseudo, complex_contains_scope};
    fn plain(c: &Compound) -> bool {
        c.pseudos.iter().all(|p| match p {
            Pseudo::Logical(_, args) => args
                .iter()
                .all(|a| matches!(&a[..], [only] if plain(&only.compound))),
            // What these see changing recomputes everything below, as `scan_boundary` says.
            Pseudo::Has(args) => !args.iter().any(|a| complex_contains_scope(&a.parts)),
            Pseudo::State(_) | Pseudo::Nth(_) | Pseudo::Only { .. } => true,
            _ => false,
        })
    }
    let told_by_element = |sel: &Selector| {
        sel.pseudo_element.is_none()
            && sel.part.is_empty()
            && sel.parts.iter().all(|p| plain(&p.compound))
            && match sel.parts.as_slice() {
                [_] => true,
                [root, tail] => {
                    root.compound.scope != 0
                        && matches!(tail.combinator, Combinator::Descendant | Combinator::Child)
                }
                _ => false,
            }
    };
    let mut blocks = sheets.iter().flat_map(|s| &s.scopes);
    blocks.all(|b| {
        b.start
            .as_ref()
            .is_some_and(|start| start.iter().chain(&b.end).all(told_by_element))
    }) && sheets.iter().all(|s| {
        s.rules
            .iter()
            .filter(|r| r.scope.is_some())
            .all(|r| r.selectors.iter().all(|sel| !escapes_root(&sel.parts)))
    })
}

/// Whether a scoped selector can match an element outside its scoping root's subtree: a sibling
/// combinator directly after a compound that contains `:scope` (also inside logical arguments)
/// can move from the root to its sibling.
fn escapes_root(parts: &[crate::selector::Part]) -> bool {
    (1..parts.len()).any(|i| {
        matches!(
            parts[i].combinator,
            Combinator::NextSibling | Combinator::SubsequentSibling
        ) && compound_contains_scope(&parts[i - 1].compound)
    }) || parts.iter().any(|p| {
        p.compound.pseudos.iter().any(|pseudo| match pseudo {
            Pseudo::Logical(_, args)
            | Pseudo::NthOf { of: args, .. }
            | Pseudo::Host(args)
            | Pseudo::HostContext(args) => args.iter().any(|a| escapes_root(a)),
            Pseudo::Has(rels) => rels.iter().any(|r| escapes_root(&r.parts)),
            _ => false,
        })
    })
}

pub(crate) struct ScopeTracker {
    /// Global scope index -> (sheet, index in the sheet).
    scopes: Vec<(usize, usize)>,
    /// Of each of these, what an element must have for the start and the end selectors.
    needs: Vec<[Vec<Need>; 2]>,
    /// Sheet -> the global index of its first scope, for the sheets that have any.
    base: HashMap<usize, usize>,
    /// Per element depth of the current path: per scope, the scoping roots the element is in
    /// scope of, farthest first.
    levels: Vec<Vec<Vec<ScopeRoot>>>,
    /// The element last visited at each path depth, so that the level at a sibling's depth is
    /// only read when it really is the previous element sibling's.
    visited: Vec<NodeId>,
}

/// The scoping root and limit tests one style computation of `nodes` nodes may do.
pub(crate) fn eval_budget(nodes: usize) -> u64 {
    EVAL_BUDGET_BASE.saturating_add(EVAL_BUDGET_PER_NODE.saturating_mul(nodes as u64))
}

/// Whether any selector matches the last element of `path` with `:scope` being `scope`. Those it
/// cannot match (`needs`) spend nothing.
fn any_matches(
    (sels, needs): (&[Selector], &[Need]),
    path: &[ElementInfo<'_>],
    filter: &AncestorFilter,
    budget: &mut MatchBudget,
    scope: Option<NodeId>,
    evals: &mut u64,
) -> bool {
    let Some(el) = path.last() else {
        return false;
    };
    for (sel, need) in sels.iter().zip(needs) {
        if !need.may_match(el, filter) {
            continue;
        }
        if *evals == 0 {
            return false;
        }
        *evals -= 1;
        if matches_scoped(sel, path, filter, budget, scope) {
            return true;
        }
    }
    false
}

impl ScopeTracker {
    /// The tracker of one tree: `sheets` are those of the tree, with their numbers.
    pub(crate) fn new<'s>(sheets: impl Iterator<Item = (usize, &'s Stylesheet)>) -> Self {
        let mut scopes = Vec::new();
        let mut base = HashMap::new();
        let mut blocks: HashMap<usize, &Stylesheet> = HashMap::new();
        for (si, sheet) in sheets {
            if sheet.scopes.is_empty() {
                continue;
            }
            base.insert(si, scopes.len());
            blocks.insert(si, sheet);
            for li in 0..sheet.scopes.len() {
                if scopes.len() < MAX_TRACKED_SCOPES {
                    scopes.push((si, li));
                }
            }
        }
        let needs = |sels: &[Selector]| sels.iter().map(Need::of).collect();
        let needs = scopes.iter().map(|&(si, li)| {
            let block = blocks.get(&si).and_then(|s| s.scopes.get(li));
            block.map_or_else(Default::default, |b| {
                [needs(b.start.as_deref().unwrap_or_default()), needs(&b.end)]
            })
        });
        ScopeTracker {
            needs: needs.collect(),
            scopes,
            base,
            levels: Vec::new(),
            visited: Vec::new(),
        }
    }

    /// The global index of scope `local` of sheet `sheet`, or `None` when it is not tracked.
    pub(crate) fn global(&self, sheet: usize, local: usize) -> Option<usize> {
        let g = self.base.get(&sheet)?.checked_add(local)?;
        (g < self.scopes.len()).then_some(g)
    }

    /// The scoping roots (nearest last) that the element at `depth` of the path is in scope of
    /// for the scope `g`.
    pub(crate) fn roots(&self, g: usize, depth: usize) -> &[ScopeRoot] {
        self.levels
            .get(depth)
            .and_then(|l| l.get(g))
            .map_or(&[], |v| v.as_slice())
    }

    /// Computes the scope state of the last element of `path`. `filter` must hold the features
    /// of its ancestors; the state of the ancestors must be the current one.
    pub(crate) fn enter(
        &mut self,
        sheets: &[&Stylesheet],
        path: &[ElementInfo<'_>],
        filter: &AncestorFilter,
        budget: &mut MatchBudget,
        evals: &mut u64,
    ) {
        if self.scopes.is_empty() {
            return;
        }
        let d = path.len() - 1;
        let node = path[d].node;
        // A following element sibling inherits the roots that were attached to the previous
        // sibling itself (a root at this same depth), one sibling hop further away. The levels
        // are only read when the previous visited element at this depth is that DOM sibling.
        let prev_sibling = path[d].prev_element_sibling();
        let prev_level = if prev_sibling.is_some_and(|p| self.visited.get(d) == Some(&p))
            && d < self.levels.len()
        {
            Some(std::mem::take(&mut self.levels[d]))
        } else {
            None
        };
        self.levels.truncate(d);
        self.visited.truncate(d);
        self.visited.push(node);
        let mut level: Vec<Vec<ScopeRoot>> = Vec::with_capacity(self.scopes.len());
        for g in 0..self.scopes.len() {
            let (si, li) = self.scopes[g];
            let sheet = sheets[si];
            let sb = &sheet.scopes[li];
            let [starts, ends] = &self.needs[g];
            let mut roots: Vec<ScopeRoot> = d
                .checked_sub(1)
                .and_then(|p| self.levels.get(p))
                .and_then(|l| l.get(g))
                .cloned()
                .unwrap_or_default();
            if let Some(prev) = prev_level.as_ref().and_then(|l| l.get(g)) {
                for r in prev.iter().filter(|r| r.depth == d as u32) {
                    roots.push(ScopeRoot {
                        node: r.node,
                        depth: r.depth,
                        hops: r.hops.saturating_add(1),
                    });
                }
            }
            if roots.len() > MAX_SCOPE_ROOTS {
                roots.drain(..roots.len() - MAX_SCOPE_ROOTS);
            }
            // The element is a scoping limit of the roots whose `<scope-end>` it matches.
            if !sb.end.is_empty() {
                roots.retain(|r| {
                    !any_matches((&sb.end, ends), path, filter, budget, Some(r.node), evals)
                });
            }
            let parent_roots: Option<&Vec<ScopeRoot>> =
                sb.parent.map(|pl| &level[self.base[&si] + pl]);
            let is_root = match (&sb.start, parent_roots) {
                (None, outer) => {
                    outer.is_none_or(|o| !o.is_empty())
                        && match sheet.scope_owner {
                            Some(n) => node == n,
                            None => d == 0,
                        }
                }
                (Some(sels), None) => {
                    any_matches((sels, starts), path, filter, budget, None, evals)
                }
                (Some(sels), Some(outer)) => outer.iter().rev().any(|r| {
                    any_matches((sels, starts), path, filter, budget, Some(r.node), evals)
                }),
            };
            if is_root {
                roots.push(ScopeRoot {
                    node,
                    depth: d as u32,
                    hops: 0,
                });
                if roots.len() > MAX_SCOPE_ROOTS {
                    roots.remove(0);
                }
            }
            level.push(roots);
        }
        self.levels.push(level);
    }
}
