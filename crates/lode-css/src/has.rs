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
//! if nothing went (see [`HasRule::stays`]). The same tells what an answer was that is not known.
//! And most `:has()` of a big sheet look for something that the page does not have at all: the
//! names of the document say so for every anchor at once.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use lode_dom::{Document, ElementData, NodeId};

use crate::invalidation::Targets;
use crate::restyle::DirtyRoot;
use crate::selector::{
    AnchorKey, HasRule, HasRules, MatchBudget, NamesOfNew, SiblingIndex, has_matches, names_of,
};

/// `:has()` node visits that one restyle spends on finding out what changed. The anchors after
/// that count as changed.
const VISITS: u64 = 200_000;
/// Most answers kept. All are forgotten when there are more.
const MAX_ANSWERS: usize = 8192;
/// Most inserted elements whose names are looked at.
const MAX_NEW: usize = 2000;
/// So many `:has()` are worth it to look up the names of the whole document before all is matched.
const MANY_RULES: usize = 8;
/// Most names kept of the document. They are looked up again when there are more.
const MAX_NAMES: usize = 1 << 16;

/// Whether an element had what the `:has()` rule with this index asks for, at the last restyle.
#[derive(Clone, Debug, Default)]
pub(crate) struct Answers {
    known: HashMap<(NodeId, u32), bool, lode_dom::NodeHashing>,
    /// Every name that an element of the document has, once a change asked for it, and maybe
    /// some that one had.
    names: Option<Arc<NamesOfNew>>,
}

/// Whether an element has a name that is needed for a match of a `:has()`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Needed {
    /// Maybe.
    There,
    /// None has now.
    Missing,
    /// None has now, and none had at the last restyle.
    NeverThere,
}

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
        answers.names = None;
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
    let had_names = answers.follow_names(doc, roots, concerned.contains(&true));
    if !concerned.contains(&true) {
        return Some(());
    }
    let needed: Vec<Needed> = rules
        .all()
        .iter()
        .map(|rule| match &answers.names {
            Some(names) if !rule.host && rule.is_without(names) => match had_names {
                true => Needed::NeverThere,
                false => Needed::Missing,
            },
            _ => Needed::There,
        })
        .collect();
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
    let came: lode_dom::NodeSet = roots.iter().flat_map(|r| r.added.iter().copied()).collect();
    let is_new = |node: NodeId| {
        !came.is_empty()
            && std::iter::successors(Some(node), |&n| doc.node(n).parent())
                .any(|n| came.contains(&n))
    };
    let mut budget = MatchBudget::new(VISITS).with_has_budget(VISITS);
    budget.set_names(answers.names());
    let mut anchor = |node: NodeId, data: &ElementData, as_sibling: bool| {
        rules.for_anchor(data, |i| {
            let rule = &rules.all()[i as usize];
            let needed = needed[i as usize];
            if !concerned[i as usize]
                || (as_sibling && !rule.sibling)
                || needed == Needed::NeverThere
            {
                return;
            }
            let stays = stays[i as usize];
            if let Some(stays) = stays
                && let Some(&known) = answers.known.get(&(node, i))
                && stays[usize::from(known)]
            {
                return;
            }
            let now = match needed {
                Needed::There if rule.host => None,
                Needed::There => has_matches(&rule.args, doc, node, siblings, &mut budget),
                Needed::Missing | Needed::NeverThere => Some(false),
            };
            let before = match now {
                Some(now) => {
                    let known = answers.known.insert((node, i), now);
                    // What would have stayed if it had been the other was not.
                    let told = stays.is_some_and(|s| s[usize::from(!now)]);
                    known.or_else(|| (told && !is_new(node)).then_some(now))
                }
                None => {
                    answers.known.remove(&(node, i));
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
    if answers.known.len() > MAX_ANSWERS {
        answers.known.clear();
    }
    Some(())
}

/// The names of every element of `doc`.
fn names_of_all(doc: &Document) -> Option<Arc<NamesOfNew>> {
    NamesOfNew::of(doc, std::iter::once(doc.root()), usize::MAX).map(Arc::new)
}

impl Answers {
    /// For a document whose styles are computed, with the rules `rules`: no answer is known.
    pub(crate) fn new(doc: &Document, rules: &HasRules) -> Answers {
        Answers {
            known: HashMap::default(),
            names: (rules.all().len() >= MANY_RULES)
                .then(|| names_of_all(doc))
                .flatten(),
        }
    }

    pub(crate) fn names(&self) -> Option<Arc<NamesOfNew>> {
        self.names.clone()
    }

    /// Brings the names of the document up to date with what `roots` changed. Whether they were
    /// known before; `find`: they are looked up if not.
    fn follow_names(&mut self, doc: &Document, roots: &[&DirtyRoot], find: bool) -> bool {
        if self.names.as_ref().is_some_and(|n| n.len() > MAX_NAMES) {
            self.names = None;
        }
        let Some(names) = &mut self.names else {
            if find {
                self.names = names_of_all(doc);
            }
            return false;
        };
        let names = Arc::make_mut(names);
        let below = roots.iter().filter(|r| r.subtree).map(|r| r.node);
        let came = roots.iter().flat_map(|r| r.added.iter().copied());
        for top in below.chain(came).filter(|&n| doc.get(n).is_some()) {
            let elements = doc.descendants(top).filter_map(|n| doc.element(n));
            names.add(elements.flat_map(names_of));
        }
        let other = roots.iter().filter(|r| !r.attrs.is_empty());
        let other = other.filter_map(|r| doc.element(r.node));
        names.add(other.flat_map(names_of));
        true
    }

    /// Keeps the answers of the rules `old` for those of them that are among the rules `new`.
    pub(crate) fn renumber(&mut self, old: &HasRules, new: &HasRules) {
        if self.known.is_empty() {
            return;
        }
        let now: Vec<Option<u32>> = old
            .all()
            .iter()
            .map(|a| new.all().iter().position(|b| a.asks_the_same(b)))
            .map(|i| i.map(|i| i as u32))
            .collect();
        self.known = std::mem::take(&mut self.known)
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
        if self.known.is_empty() {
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
        self.known.retain(|(node, i), _| {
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
