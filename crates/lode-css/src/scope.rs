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
//! generations between the root and the element, fewer being better, in the cascade after
//! specificity and before order of appearance. Rules outside every `@scope` have infinite
//! proximity.
//!
//! The walk is pre-order, so for each element the set of scoping roots in scope of it is derived
//! from its parent's: the roots whose limit the element is are dropped, and the element is added
//! when it is itself a root. The sets live in a stack parallel to the cascade's ancestor path.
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
use crate::selector::{AncestorFilter, ElementInfo, MatchBudget, Selector, matches_scoped};

/// `@scope` blocks tracked across all sheets of one style computation.
pub(crate) const MAX_TRACKED_SCOPES: usize = 256;
/// Scoping roots remembered per scope and element (the nearest ones).
pub(crate) const MAX_SCOPE_ROOTS: usize = 8;
const EVAL_BUDGET_BASE: u64 = 1 << 16;
const EVAL_BUDGET_PER_NODE: u64 = 64;

/// A shortened traversal has to see exactly the same scope roots and limits
/// as a full traversal. Restrict boundaries to names on the current element
/// (optionally relative to a remembered root) and prove that even a full
/// traversal cannot spend the shared evaluation budget. A host may be
/// entered in its own tree as well as in its parent's tree.
pub(crate) fn incremental(sheets: &[&Stylesheet]) -> bool {
    use crate::selector::Combinator;
    let mut remaining = EVAL_BUDGET_PER_NODE / 2;
    for block in sheets.iter().flat_map(|s| &s.scopes) {
        let Some(start) = &block.start else {
            return false;
        };
        for (selectors, cost) in [
            (
                start,
                if block.parent.is_some() {
                    MAX_SCOPE_ROOTS
                } else {
                    1
                },
            ),
            (&block.end, MAX_SCOPE_ROOTS),
        ] {
            for sel in selectors {
                let Some(next) = remaining.checked_sub(cost as u64) else {
                    return false;
                };
                remaining = next;
                if sel.pseudo_element.is_some()
                    || !sel.part.is_empty()
                    || sel.parts.iter().any(|p| !p.compound.pseudos.is_empty())
                {
                    return false;
                }
                match sel.parts.as_slice() {
                    [_] => {}
                    [root, tail]
                        if root.compound.scope != 0
                            && matches!(
                                tail.combinator,
                                Combinator::Descendant | Combinator::Child
                            ) => {}
                    _ => return false,
                }
            }
        }
    }
    true
}

pub(crate) struct ScopeTracker {
    /// Global scope index -> (sheet, index in the sheet).
    scopes: Vec<(usize, usize)>,
    /// Sheet -> the global index of its first scope, for the sheets that have any.
    base: HashMap<usize, usize>,
    /// Per element depth of the current path: per scope, the depths of the path entries that are
    /// scoping roots the element is in scope of, farthest first.
    levels: Vec<Vec<Vec<u32>>>,
}

/// The scoping root and limit tests one style computation of `nodes` nodes may do.
pub(crate) fn eval_budget(nodes: usize) -> u64 {
    EVAL_BUDGET_BASE.saturating_add(EVAL_BUDGET_PER_NODE.saturating_mul(nodes as u64))
}

/// Whether any selector matches the last element of `path` with `:scope` being `scope`.
fn any_matches(
    sels: &[Selector],
    path: &[ElementInfo<'_>],
    filter: &AncestorFilter,
    budget: &mut MatchBudget,
    scope: Option<NodeId>,
    evals: &mut u64,
) -> bool {
    for sel in sels {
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
        for (si, sheet) in sheets {
            if sheet.scopes.is_empty() {
                continue;
            }
            base.insert(si, scopes.len());
            for li in 0..sheet.scopes.len() {
                if scopes.len() < MAX_TRACKED_SCOPES {
                    scopes.push((si, li));
                }
            }
        }
        ScopeTracker {
            scopes,
            base,
            levels: Vec::new(),
        }
    }

    /// The global index of scope `local` of sheet `sheet`, or `None` when it is not tracked.
    pub(crate) fn global(&self, sheet: usize, local: usize) -> Option<usize> {
        let g = self.base.get(&sheet)?.checked_add(local)?;
        (g < self.scopes.len()).then_some(g)
    }

    /// The scoping roots (depths in the path, nearest last) that the element at `depth` of the
    /// path is in scope of for the scope `g`.
    pub(crate) fn roots(&self, g: usize, depth: usize) -> &[u32] {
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
        self.levels.truncate(d);
        let mut level: Vec<Vec<u32>> = Vec::with_capacity(self.scopes.len());
        for g in 0..self.scopes.len() {
            let (si, li) = self.scopes[g];
            let sheet = sheets[si];
            let sb = &sheet.scopes[li];
            let mut roots: Vec<u32> = d
                .checked_sub(1)
                .and_then(|p| self.levels.get(p))
                .and_then(|l| l.get(g))
                .cloned()
                .unwrap_or_default();
            // The element is a scoping limit of the roots whose `<scope-end>` it matches.
            if !sb.end.is_empty() {
                roots.retain(|&r| {
                    let root = path[r as usize].node;
                    !any_matches(&sb.end, path, filter, budget, Some(root), evals)
                });
            }
            let parent_roots: Option<&Vec<u32>> = sb.parent.map(|pl| &level[self.base[&si] + pl]);
            let is_root = match (&sb.start, parent_roots) {
                (None, outer) => {
                    outer.is_none_or(|o| !o.is_empty())
                        && match sheet.scope_owner {
                            Some(n) => path[d].node == n,
                            None => d == 0,
                        }
                }
                (Some(sels), None) => any_matches(sels, path, filter, budget, None, evals),
                (Some(sels), Some(outer)) => outer.iter().rev().any(|&p| {
                    let outer_root = path[p as usize].node;
                    any_matches(sels, path, filter, budget, Some(outer_root), evals)
                }),
            };
            if is_root {
                roots.push(d as u32);
                if roots.len() > MAX_SCOPE_ROOTS {
                    roots.remove(0);
                }
            }
            level.push(roots);
        }
        self.levels.push(level);
    }
}
