//! What a mutation can change through `:has()`, for the incremental restyle.
//!
//! The arguments of `:has()` are matched below its anchor (or below and after it, for `+` and
//! `~`). A mutation can therefore only change it for the ancestors of the change, and for the
//! siblings of those. Of these, only elements that have what the selector asks of its anchor
//! (its class, id or type) can be meant, and only selectors whose arguments name what changed.
//!
//! What is restyled for an anchor depends on where it is in its selector. An anchor that is the
//! subject (`section:has(img)`) is recomputed itself. For one that is not
//! (`body:has(dialog[open]) main`) everything below it, or next to it, would be: so the
//! arguments are matched again, and nothing is restyled if the answer is what it was. The answers
//! are kept in [`Answers`]; one that is not known yet counts as changed. The same is done for a
//! subject, which mostly has far more rules to match than the one with `:has()`.
//!
//! Where elements only came or went, most arguments (`:has(.badge)`) need not be matched again:
//! a match that was not there needs a new element with that class, and one that was there stays
//! if nothing went (see [`HasRule::stays`]).

use std::collections::{HashMap, HashSet};

use lode_dom::{Document, ElementData, NodeId};

use crate::invalidation::Targets;
use crate::restyle::DirtyRoot;
use crate::selector::{
    AnchorKey, HasRule, HasRules, MatchBudget, NamesOfNew, SiblingIndex, has_matches,
};

/// `:has()` node visits that one restyle spends on finding out what changed. The anchors after
/// that count as changed.
const VISITS: u64 = 200_000;
/// Most answers kept. All are forgotten when there are more.
const MAX_ANSWERS: usize = 8192;
/// Most inserted elements whose names are looked at.
const MAX_NEW: usize = 2000;

/// Whether an element had what the `:has()` rule with this index asks for, at the last restyle.
#[derive(Clone, Debug, Default)]
pub(crate) struct Answers(HashMap<(NodeId, u32), bool, lode_dom::NodeHashing>);

/// What must be recomputed for an anchor.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    Element,
    Subtree,
    /// The parent's subtree: the siblings and all below them.
    Siblings,
}

/// The union of what a set of roots records.
struct Changed<'r> {
    /// The classes elements gained and lost (`None`: not known).
    classes: Option<Vec<String>>,
    attrs: HashSet<&'r str>,
    state: lode_dom::States,
    text: bool,
    tree: bool,
}

impl Changed<'_> {
    fn matters(&self, names: &crate::selector::Names) -> bool {
        names.state_matters(self.state)
            || self.attrs.iter().any(|&a| match a {
                "class" => names.classes_matter(self.classes.as_deref()),
                a => names.attr_matters(a),
            })
    }

    fn concerns(&self, rule: &HasRule) -> bool {
        self.tree || (self.text && rule.text) || self.matters(&rule.names)
    }
}

/// Calls `reach` for every anchor of `rules` that `roots` (all in the document) can have changed,
/// with what that matters to besides the anchor.
/// `None` when the change can matter to an anchor below it: everything must be restyled.
pub(crate) fn invalidate(
    doc: &Document,
    rules: &HasRules,
    roots: &[&DirtyRoot],
    classes: Option<Vec<String>>,
    siblings: &SiblingIndex,
    answers: &mut Answers,
    mut reach: impl FnMut(NodeId, Reach, &Targets),
) -> Option<()> {
    if rules.is_empty() {
        return Some(());
    }
    answers.forget_changed(doc, rules, roots, classes.as_deref());
    let changed = Changed {
        classes,
        attrs: roots
            .iter()
            .flat_map(|r| r.attrs.iter().map(String::as_str))
            .collect(),
        state: roots.iter().fold(Default::default(), |mut all, r| {
            all |= r.state;
            all
        }),
        text: roots.iter().any(|r| r.text),
        tree: roots.iter().any(|r| r.children()),
    };
    let concerned: Vec<bool> = rules.all().iter().map(|r| changed.concerns(r)).collect();
    let mut sibling_rules = false;
    for (rule, _) in rules.all().iter().zip(&concerned).filter(|(_, c)| **c) {
        if changed.matters(&rule.outer) || (changed.tree && rule.outer_places) {
            return None;
        }
        sibling_rules |= rule.sibling;
    }
    if !concerned.contains(&true) {
        return Some(());
    }
    // Only elements came and went, and nothing about the others that the rule reads changed.
    let new = (changed.tree && !roots.iter().any(|r| r.subtree))
        .then(|| {
            // One that came can have gone since, and be freed.
            let there = |n: &NodeId| doc.get(*n).is_some();
            let added = roots.iter().flat_map(|r| r.added.iter().copied());
            let added = added.filter(there);
            NamesOfNew::of(doc, added, MAX_NEW)
        })
        .flatten();
    let removed = roots.iter().any(|r| r.removed);
    // By rule, the answers that stay.
    let stays: Vec<Option<[bool; 2]>> = rules
        .all()
        .iter()
        .map(|rule| {
            let names = new.as_ref()?;
            let read = changed.matters(&rule.names) || (changed.text && rule.text);
            (!read).then(|| [false, true].map(|known| rule.stays(known, names, removed)))
        })
        .collect();
    let mut budget = MatchBudget::new(VISITS).with_has_budget(VISITS);
    let mut anchor = |node: NodeId, data: &ElementData, as_sibling: bool| {
        rules.for_anchor(data, |i| {
            let rule = &rules.all()[i as usize];
            if !concerned[i as usize] || (as_sibling && !rule.sibling) {
                return;
            }
            if let Some(stays) = stays[i as usize]
                && let Some(&known) = answers.0.get(&(node, i))
                && stays[usize::from(known)]
            {
                return;
            }
            let now = (!rule.host)
                .then(|| has_matches(&rule.args, doc, node, siblings, &mut budget))
                .flatten();
            let before = match now {
                Some(now) => answers.0.insert((node, i), now),
                None => {
                    answers.0.remove(&(node, i));
                    None
                }
            };
            if now.is_none() || before != now {
                let to = rule.reach().unwrap_or(Reach::Element);
                reach(node, to, rules.targets(i));
            }
        });
    };
    // The siblings below a parent that was looked at, and the ancestors that were.
    let mut rows: lode_dom::NodeSet = lode_dom::NodeSet::default();
    let mut seen: lode_dom::NodeSet = lode_dom::NodeSet::default();
    let mut row = |parent: NodeId, anchor: &mut dyn FnMut(NodeId, &ElementData, bool)| {
        if sibling_rules && rows.insert(parent) {
            for c in doc.children(parent) {
                if let Some(data) = doc.element(c) {
                    anchor(c, data, true);
                }
            }
        }
    };
    for r in roots {
        if r.children() {
            row(r.node, &mut anchor);
        }
        let mut cur = Some(r.node);
        while let Some(n) = cur.filter(|&n| seen.insert(n)) {
            if let Some(data) = doc.element(n) {
                anchor(n, data, false);
            }
            cur = doc.node(n).parent();
            if let Some(p) = cur {
                row(p, &mut anchor);
            }
        }
    }
    if answers.0.len() > MAX_ANSWERS {
        answers.0.clear();
    }
    Some(())
}

impl Answers {
    /// Keeps the answers of the rules `old` for those of them that are among the rules `new`.
    pub(crate) fn renumber(&mut self, old: &HasRules, new: &HasRules) {
        if self.0.is_empty() {
            return;
        }
        let now: Vec<Option<u32>> = old
            .all()
            .iter()
            .map(|a| new.all().iter().position(|b| a.asks_the_same(b)))
            .map(|i| i.map(|i| i as u32))
            .collect();
        self.0 = std::mem::take(&mut self.0)
            .into_iter()
            .filter_map(|((node, i), known)| Some(((node, now[i as usize]?), known)))
            .collect();
    }

    /// Forgets what was known of elements that may have been out of sight: changes are only
    /// followed for elements in the document, and only for the anchors that they are by their
    /// class and id.
    fn forget_changed(
        &mut self,
        doc: &Document,
        rules: &HasRules,
        roots: &[&DirtyRoot],
        classes: Option<&[String]>,
    ) {
        if self.0.is_empty() {
            return;
        }
        let with = |name: &str| -> lode_dom::NodeSet {
            let has = |r: &&&DirtyRoot| r.attrs.iter().any(|a| a == name);
            roots.iter().filter(has).map(|r| r.node).collect()
        };
        let (other_class, other_id) = (with("class"), with("id"));
        // Where nothing more is known, anything below may have come.
        let below: lode_dom::NodeSet = roots.iter().filter(|r| r.subtree).map(|r| r.node).collect();
        let came: lode_dom::NodeSet = roots.iter().flat_map(|r| r.added.iter().copied()).collect();
        self.0.retain(|(node, i), _| {
            let renamed = match rules.all().get(*i as usize).map(HasRule::key) {
                Some(AnchorKey::Any | AnchorKey::Tag(_)) => false,
                Some(AnchorKey::Class(c)) => {
                    other_class.contains(node)
                        && classes.is_none_or(|all| all.iter().any(|k| k.eq_ignore_ascii_case(c)))
                }
                Some(AnchorKey::Id(_)) => other_id.contains(node),
                None => true,
            };
            if renamed || came.contains(node) || !doc.contains(*node) {
                return false;
            }
            (below.is_empty() && came.is_empty()) || {
                let mut top = *node;
                while let Some(p) = doc.node(top).parent() {
                    if below.contains(&p) || came.contains(&p) {
                        return false;
                    }
                    top = p;
                }
                top == doc.root()
            }
        });
    }
}
