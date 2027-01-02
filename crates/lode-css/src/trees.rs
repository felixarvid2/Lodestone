//! Style sheets of shadow trees: which rules an element sees, and from where (CSS Scoping 1 §3,
//! CSS Shadow Parts 1).
//!
//! The rules of a sheet only match in the tree the sheet belongs to: the document's sheets in
//! the document, those of a shadow root ([`crate::Stylesheet::add_to_tree`]) in its shadow tree;
//! the user agent's match everywhere. [`RuleSets`] has one [`RuleIndex`] per tree, or rather per
//! distinct list of sheets, as the many shadow roots of one component have the same.
//!
//! Three kinds of selectors reach over the border of a tree, so one element can be seen from
//! several trees ([`Seen`]): its own shadow tree sees it as `:host`, the trees of the slots it is
//! assigned to see it through `::slotted()`, and the trees above its own see it as a `::part()`.
//! A [`View`] is what the selectors of one of those trees are matched against. Of two normal
//! declarations, the one from the outer tree wins; of two important ones, the inner
//! (CSS Scoping 1 §3.3.1): [`View::rank`].
//!
//! Selectors see the DOM tree of each tree on its own, but elements inherit from their parent in
//! the *flat tree*, so [`TreeStack`] keeps one path of ancestors per tree next to the one chain
//! of flat ancestors the walk is in.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lode_dom::{Document, NodeId};

use crate::cascade::{
    Hit, IndexCore, LayerKeys, MAX_INDEXED_SELECTORS, RuleIndex, layer_keys, order_hits,
};
use crate::env::Environment;
use crate::properties::Declaration;
use crate::scope::ScopeTracker;
use crate::selector::{AncestorFilter, ElementInfo, MatchBudget};
use crate::{Origin, PseudoElement, Stylesheet, Viewport};

/// The [`View::rank`] of the tree an element is in. Rules that see it as a part rank above it,
/// from the nearest tree outwards, and those that see it slotted below it, inwards.
pub(crate) const OWN_RANK: u8 = 128;
const HOST_RANK: u8 = 0;
/// Most entries in the lists of sheets of all trees together: a sheet counts once per distinct
/// list it is in. The lists after that are cut.
const MAX_LISTED_SHEETS: usize = 1 << 16;
/// Most mappings of one `exportparts` attribute that are read.
const MAX_EXPORTED_PARTS: usize = 256;

/// The sheets of a style computation as one list, where every sheet belongs to one tree (or to
/// all, from the user agent). A sheet in several distinct lists is there once for each.
pub(crate) struct SheetList<'a> {
    pub(crate) sheets: Vec<&'a Stylesheet>,
    /// The sheets of the document (with those of the user agent) are the first ones.
    document: usize,
    /// The other distinct lists, as ranges of `sheets`.
    lists: Vec<std::ops::Range<usize>>,
    /// Shadow root to its list.
    of: lode_dom::NodeMap<usize>,
}

impl<'a> SheetList<'a> {
    pub(crate) fn new(doc: &Document, all: &[&'a Stylesheet]) -> Self {
        let mut out = SheetList {
            sheets: all.iter().filter(|s| s.trees.is_empty()).copied().collect(),
            document: 0,
            lists: Vec::new(),
            of: Default::default(),
        };
        out.document = out.sheets.len();
        if out.document == all.len() || !doc.has_shadow_roots() {
            return out;
        }
        let mut lists: lode_dom::NodeMap<Vec<(u32, usize)>> = lode_dom::NodeMap::default();
        let mut roots: Vec<NodeId> = Vec::new();
        for (i, sheet) in all.iter().enumerate() {
            for &(root, order) in &sheet.trees {
                lists
                    .entry(root)
                    .or_insert_with(|| {
                        roots.push(root);
                        Vec::new()
                    })
                    .push((order, i));
            }
        }
        let mut seen: HashMap<Vec<usize>, usize> = HashMap::new();
        for root in roots {
            let Some(mut list) = lists.remove(&root) else {
                continue;
            };
            list.sort_unstable();
            let list: Vec<usize> = list.into_iter().map(|(_, i)| i).collect();
            let at = match seen.get(&list) {
                Some(&at) => at,
                None => {
                    let start = out.sheets.len();
                    let room = (out.document + MAX_LISTED_SHEETS).saturating_sub(start);
                    out.sheets.extend(list.iter().take(room).map(|&i| all[i]));
                    out.lists.push(start..out.sheets.len());
                    seen.insert(list, out.lists.len() - 1);
                    out.lists.len() - 1
                }
            };
            out.of.insert(root, at);
        }
        out
    }

    /// The sheets that apply to the document itself: also those of rules that are global.
    pub(crate) fn document(&self) -> &[&'a Stylesheet] {
        &self.sheets[..self.document]
    }
}

/// The rules of every tree of a document.
pub(crate) struct RuleSets<'a> {
    document: RuleIndex<'a>,
    /// The user agent's rules alone, for elements in shadow trees.
    user_agent: Option<RuleIndex<'a>>,
    shadow: Vec<RuleIndex<'a>>,
    of: &'a lode_dom::NodeMap<usize>,
    kept: Arc<KeptSets>,
}

impl std::ops::Deref for RuleSets<'_> {
    type Target = KeptSets;
    fn deref(&self) -> &KeptSets {
        &self.kept
    }
}

/// The indexes of [`RuleSets`], apart from the sheets. A restyle has the sheets, the viewport and
/// the environment of the computation before it, and most of them are of a few elements: indexing
/// every rule again would cost more than the restyle.
pub(crate) struct KeptSets {
    document_rules: Arc<IndexCore>,
    user_agent_rules: Option<Arc<IndexCore>>,
    shadow_rules: Vec<Arc<IndexCore>>,
    /// The sheets the indexes are of, and how they are divided into lists.
    sheets: Vec<Stylesheet>,
    lists: (usize, Vec<std::ops::Range<usize>>),
    /// Per sheet, per layer of the sheet: the cascade keys of the layer, or `None` when it was
    /// dropped (layer cap) or never established.
    pub(crate) layer_keys: LayerKeys,
    /// The custom highlights that rules name (`::highlight(x)`).
    pub(crate) highlights: Vec<Arc<str>>,
    /// Whether any `@starting-style` selector, `::first-line`, `::selection` or `::target-text`
    /// rule is indexed.
    pub(crate) has_starting: bool,
    pub(crate) has_first_line: bool,
    pub(crate) has_marker: bool,
    pub(crate) has_selection: bool,
    pub(crate) has_target_text: bool,
    /// What the selectors of the sheets depend on.
    pub(crate) features: Arc<crate::selector::Features>,
    /// Numbers for the sheets that later indexes in the same document give to them too: a rule
    /// is the same one, with the same effect, when its sheet has the same number.
    pub(crate) sheet_ids: Vec<u64>,
}

impl std::fmt::Debug for KeptSets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeptSets")
            .field("sheets", &self.sheets.len())
            .finish_non_exhaustive()
    }
}

impl KeptSets {
    pub(crate) fn build(
        doc: &Document,
        list: &SheetList<'_>,
        viewport: Viewport,
        env: Environment,
        before: Option<&KeptSets>,
    ) -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let sheets = &list.sheets[..];
        // The sheets of the document stay in their order, and what comes or goes among them only
        // has rules (see `sheet_roots`). Those of the shadow trees can come in another order.
        let same_trees = |b: &KeptSets| {
            let (old, new) = (&b.sheets[b.lists.0..], &sheets[list.document..]);
            old.len() == new.len()
                && old.iter().zip(new).all(|(a, b)| a.is(b))
                && b.lists.1.len() == list.lists.len()
                && b.lists.1.iter().zip(&list.lists).all(|(a, l)| {
                    a.start - b.lists.0 == l.start - list.document && a.len() == l.len()
                })
        };
        let mut from = 0;
        let mut old_id = |i: usize| {
            let b = before?;
            if i >= list.document {
                return same_trees(b).then(|| b.sheet_ids[b.lists.0 + i - list.document]);
            }
            let left = &b.sheets[from..b.lists.0];
            from += left.iter().position(|o| o.is(sheets[i]))? + 1;
            Some(b.sheet_ids[from - 1])
        };
        let sheet_ids = (0..sheets.len())
            .map(|i| old_id(i).unwrap_or_else(|| NEXT.fetch_add(1, Ordering::Relaxed)))
            .collect();
        let mut keys: LayerKeys = sheets.iter().map(|s| vec![None; s.layers.len()]).collect();
        let mut highlights = Vec::new();
        let mut indexed = 0;
        let mut index = |which: Vec<usize>, own_layers: bool| {
            if own_layers {
                layer_keys(sheets, &which, viewport, &env, &mut keys);
            }
            RuleIndex::build(
                sheets,
                &which,
                viewport,
                &env,
                &keys,
                &mut highlights,
                &mut indexed,
            )
        };
        let document = index((0..list.document).collect(), true);
        let user_agent = doc.has_shadow_roots().then(|| {
            let ua = |&i: &usize| sheets[i].origin == Origin::UserAgent;
            index((0..list.document).filter(ua).collect(), false)
        });
        let shadow: Vec<_> = list
            .lists
            .iter()
            .map(|r| index(r.clone().collect(), true))
            .collect();
        debug_assert!(indexed <= MAX_INDEXED_SELECTORS);
        let any = |has: fn(&IndexCore) -> bool| has(&document) || shadow.iter().any(|i| has(i));
        Arc::new(KeptSets {
            has_starting: any(|i| i.has_starting),
            has_first_line: any(|i| i.has_first_line),
            has_marker: any(|i| i.has_marker),
            has_selection: any(|i| i.has_selection()),
            has_target_text: any(|i| i.has_target_text()),
            sheets: sheets.iter().map(|&s| s.clone()).collect(),
            features: Arc::new(crate::restyle::scan_features(sheets)),
            lists: (list.document, list.lists.clone()),
            document_rules: document,
            user_agent_rules: user_agent,
            shadow_rules: shadow,
            layer_keys: keys,
            highlights,
            sheet_ids,
        })
    }

    /// Whether these are the indexes of `list` for `doc`, given the viewport and the environment
    /// they were made with, and that no sheet was replaced in place.
    pub(crate) fn fits(&self, doc: &Document, list: &SheetList<'_>) -> bool {
        self.user_agent_rules.is_some() == doc.has_shadow_roots()
            && self.lists.0 == list.document
            && self.lists.1 == list.lists
            && self.sheets.len() == list.sheets.len()
            && self.sheets.iter().zip(&list.sheets).all(|(a, b)| a.is(b))
    }
}

impl<'a> RuleSets<'a> {
    pub(crate) fn of(list: &'a SheetList<'a>, kept: Arc<KeptSets>) -> Self {
        let index = |core: &Arc<IndexCore>| RuleIndex::of(&list.sheets, core.clone());
        RuleSets {
            document: index(&kept.document_rules),
            user_agent: kept.user_agent_rules.as_ref().map(index),
            shadow: kept.shadow_rules.iter().map(index).collect(),
            of: &list.of,
            kept,
        }
    }
}

/// How the selectors of a tree see an element.
pub(crate) enum Seen<'p> {
    /// It is in the tree.
    Inside,
    /// It is the host of the tree.
    Host,
    /// It is assigned to a slot of the tree.
    Slotted,
    /// It is in a shadow tree below the tree, as the parts of these names.
    Part(Vec<&'p str>),
}

/// An element as the selectors of one tree see it.
pub(crate) struct View<'p, 'a> {
    /// The rules of the tree; an element inside a shadow tree also sees the user agent's.
    rules: [Option<&'p RuleIndex<'a>>; 2],
    pub(crate) seen: Seen<'p>,
    /// The element's ancestors in the tree and itself; for a slotted element those of the slot,
    /// for a part those of the host it is seen through.
    pub(crate) path: &'p [ElementInfo<'a>],
    /// The features of the elements of `path` before the last one, and maybe of more.
    pub(crate) filter: &'p AncestorFilter,
    pub(crate) scopes: &'p ScopeTracker,
    pub(crate) rank: u8,
}

/// One tree of the walk.
struct Tree<'a> {
    /// The shadow root; `None` for the document (and for template contents).
    root: Option<NodeId>,
    /// The index of the host in `TreeStack::chain` and in the path of its own tree.
    host: (usize, usize),
    path: Vec<ElementInfo<'a>>,
    filter: AncestorFilter,
    scopes: ScopeTracker,
}

/// The flat ancestors of the element the walk is at, and what selectors of each tree they are in
/// have to know.
pub(crate) struct TreeStack<'a> {
    doc: &'a Document,
    /// The flat ancestors, root first, each with its tree in `trees`. After
    /// [`TreeStack::enter`], without the element itself.
    chain: Vec<(NodeId, usize)>,
    /// The trees whose elements or host are in `chain`, outer ones first.
    trees: Vec<Tree<'a>>,
    /// The tree of the element being visited.
    at: usize,
    /// `@scope` root and limit tests left.
    evals: u64,
}

impl<'a> TreeStack<'a> {
    pub(crate) fn new(doc: &'a Document, document: &[&Stylesheet]) -> Self {
        TreeStack {
            doc,
            chain: Vec::new(),
            trees: vec![Tree {
                root: None,
                host: (0, 0),
                path: Vec::new(),
                filter: AncestorFilter::default(),
                scopes: ScopeTracker::new(document.iter().enumerate().map(|(i, s)| (i, *s))),
            }],
            at: 0,
            evals: crate::scope::eval_budget(doc.len()),
        }
    }

    /// Counts `tests` scope tests of earlier passes as spent in this one.
    pub(crate) fn spend_scope_tests(&mut self, tests: u64) {
        self.evals = self.evals.saturating_sub(tests);
    }

    /// The scope tests spent, or `None` when none was left.
    pub(crate) fn scope_tests(&self) -> Option<u64> {
        (self.evals > 0).then(|| crate::scope::eval_budget(self.doc.len()) - self.evals)
    }

    /// The number of flat ancestors.
    pub(crate) fn depth(&self) -> usize {
        self.chain.len()
    }

    /// The innermost flat ancestor.
    pub(crate) fn parent(&self) -> Option<NodeId> {
        self.chain.last().map(|l| l.0)
    }

    /// Leaves the innermost flat ancestor: its subtree is finished.
    pub(crate) fn leave(&mut self) {
        let Some((_, tree)) = self.chain.pop() else {
            return;
        };
        if let Some(t) = self.trees.get_mut(tree)
            && let Some(done) = t.path.pop()
        {
            t.filter.remove_all(&done.hashes);
        }
        let host = self.chain.len();
        if self
            .trees
            .last()
            .is_some_and(|t| t.root.is_some() && t.host.0 == host)
        {
            self.trees.pop();
        }
    }

    /// Reaches `el`, whose flat ancestors are exactly those on the stack.
    pub(crate) fn enter(
        &mut self,
        el: NodeId,
        info: impl FnOnce(Option<&'a str>) -> ElementInfo<'a>,
        list: &SheetList<'_>,
        budget: &mut MatchBudget,
    ) {
        let doc = self.doc;
        self.at = 0;
        if self.trees.len() > 1 {
            let up = doc.node(el).parent();
            self.at = up
                .and_then(|up| {
                    self.trees
                        .iter()
                        .rposition(|t| t.root == Some(up))
                        .or_else(|| self.chain.iter().rfind(|l| l.0 == up).map(|l| l.1))
                })
                .unwrap_or(0);
        }
        let sheets = &list.sheets[..];
        let t = &mut self.trees[self.at];
        let info = info(t.path.last().and_then(ElementInfo::lang));
        let root = doc.shadow_root(el);
        let host = root.map(|_| info.as_host());
        t.path.push(info);
        t.scopes
            .enter(sheets, &t.path, &t.filter, budget, &mut self.evals);
        if let (Some(root), Some(host)) = (root, host) {
            let position = (self.chain.len(), t.path.len() - 1);
            let own = list.of.get(&root).and_then(|&i| list.lists.get(i).cloned());
            let own = own.unwrap_or_default().map(|i| (i, sheets[i]));
            let mut inner = Tree {
                root: Some(root),
                host: position,
                path: vec![host],
                filter: AncestorFilter::default(),
                scopes: ScopeTracker::new(own),
            };
            inner
                .scopes
                .enter(sheets, &inner.path, &inner.filter, budget, &mut self.evals);
            self.trees.push(inner);
        }
    }

    /// Makes the element of the last [`TreeStack::enter`] the innermost flat ancestor.
    pub(crate) fn descend(&mut self) {
        let t = &mut self.trees[self.at];
        if let Some(me) = t.path.last() {
            t.filter.insert_all(&me.hashes);
            self.chain.push((me.node, self.at));
        }
    }

    /// How every tree with rules for it sees the element of the last [`TreeStack::enter`].
    pub(crate) fn views<'p>(&'p self, sets: &'p RuleSets<'a>) -> Views<'p, 'a> {
        let own = &self.trees[self.at];
        let rules = |t: &Tree<'_>| match t.root {
            None => Some(&sets.document),
            Some(root) => sets.of.get(&root).and_then(|&i| sets.shadow.get(i)),
        };
        let view = |t: &'p Tree<'a>, seen, len: usize, rank| View {
            rules: [rules(t), None],
            seen,
            path: &t.path[..len.min(t.path.len())],
            filter: &t.filter,
            scopes: &t.scopes,
            rank,
        };
        let mut mine = view(own, Seen::Inside, usize::MAX, OWN_RANK);
        let mut others = Vec::new();
        if own.root.is_some() {
            mine.rules[1] = sets.user_agent.as_ref();
        }
        if self.trees.len() > 1
            && let Some(me) = own.path.last()
        {
            self.outer_views(own, me, &mut others, view);
            // The slot it is assigned to is its flat parent; that one may be slotted too.
            let (mut node, mut rank) = (me.node, OWN_RANK);
            for &(slot, tree) in self.chain.iter().rev() {
                if rank == HOST_RANK + 1 || self.doc.assigned_slot(node) != Some(slot) {
                    break;
                }
                rank -= 1;
                others.push(view(&self.trees[tree], Seen::Slotted, usize::MAX, rank));
                node = slot;
            }
            if let Some(inner) = self.trees.last()
                && inner.root.is_some()
                && inner.host.0 == self.chain.len()
            {
                others.push(view(inner, Seen::Host, usize::MAX, HOST_RANK));
            }
        }
        Views {
            sets,
            own: mine,
            others,
        }
    }

    /// The views of the trees that see `me`, in the shadow tree `own`, as a part.
    fn outer_views<'p>(
        &'p self,
        own: &'p Tree<'a>,
        me: &'p ElementInfo<'a>,
        others: &mut Vec<View<'p, 'a>>,
        view: impl Fn(&'p Tree<'a>, Seen<'p>, usize, u8) -> View<'p, 'a>,
    ) {
        let Some(part) = me.data().attr("part").filter(|_| own.root.is_some()) else {
            return;
        };
        let mut names: Vec<&str> = part.split_ascii_whitespace().collect();
        let (mut inner, mut rank) = (own, OWN_RANK);
        while !names.is_empty() && inner.root.is_some() && rank < u8::MAX {
            let Some(outer) = self.chain.get(inner.host.0).map(|l| &self.trees[l.1]) else {
                return;
            };
            rank += 1;
            let host = outer.path.get(inner.host.1);
            // Forwarded to the next tree under the names the host exports.
            let next = host
                .filter(|_| outer.root.is_some())
                .and_then(|h| h.data().attr("exportparts"))
                .map(|v| exported(v, &names))
                .unwrap_or_default();
            others.push(view(
                outer,
                Seen::Part(std::mem::replace(&mut names, next)),
                inner.host.1 + 1,
                rank,
            ));
            inner = outer;
        }
    }
}

/// The names under which an `exportparts` attribute forwards the parts `names`:
/// `inner: outer, both` (CSS Shadow Parts 1 §4.1).
fn exported<'v>(value: &'v str, names: &[&str]) -> Vec<&'v str> {
    value
        .split(',')
        .take(MAX_EXPORTED_PARTS)
        .filter_map(|item| {
            let (inner, outer) = match item.split_once(':') {
                Some((i, o)) => (i.trim(), o.trim()),
                None => (item.trim(), item.trim()),
            };
            (!outer.is_empty() && names.contains(&inner)).then_some(outer)
        })
        .collect()
}

/// Every [`View`] of one element.
pub(crate) struct Views<'p, 'a> {
    pub(crate) sets: &'p RuleSets<'a>,
    own: View<'p, 'a>,
    others: Vec<View<'p, 'a>>,
}

impl<'a> Views<'_, 'a> {
    fn all(&self) -> impl Iterator<Item = (&View<'_, 'a>, &RuleIndex<'a>)> {
        std::iter::once(&self.own)
            .chain(&self.others)
            .flat_map(|v| v.rules.iter().flatten().map(move |r| (v, *r)))
    }

    /// Matching rules for the element (or for its `pseudo` generated box), one per rule and
    /// tree, in source order.
    pub(crate) fn matching(
        &self,
        budget: &mut MatchBudget,
        pseudo: Option<PseudoElement>,
    ) -> Vec<Hit> {
        self.matching_in(budget, pseudo, false)
    }

    /// [`Views::matching`] for the `@starting-style` rules only.
    pub(crate) fn matching_starting(
        &self,
        budget: &mut MatchBudget,
        pseudo: Option<PseudoElement>,
    ) -> Vec<Hit> {
        if self.sets.has_starting {
            self.matching_in(budget, pseudo, true)
        } else {
            Vec::new()
        }
    }

    fn matching_in(
        &self,
        budget: &mut MatchBudget,
        pseudo: Option<PseudoElement>,
        starting: bool,
    ) -> Vec<Hit> {
        let Some(el) = self.own.path.last() else {
            return Vec::new();
        };
        // An element is matched by some 10 to 20 rules, a generated box mostly by none.
        let mut hits = Vec::with_capacity(if pseudo.is_none() && !starting { 24 } else { 0 });
        let mut add = |v: &View<'_, 'a>, r: &RuleIndex<'a>| {
            r.matching(el, v, budget, pseudo, starting, &mut hits);
        };
        if let ([Some(rules), None], []) = (self.own.rules, &self.others[..]) {
            // An element of the document that no other tree sees.
            add(&self.own, rules);
        } else {
            for (view, rules) in self.all() {
                add(view, rules);
            }
        }
        order_hits(&mut hits);
        hits
    }

    /// The `@keyframes` rule `name`: that of the element's own tree before those of the trees
    /// that style it, and then the document's.
    pub(crate) fn keyframes(&self, name: &str) -> Option<&'a crate::animation::Keyframes> {
        self.named(|r| r.keyframes(name))
    }

    /// The declarations of the `@position-try` rule `name`, looked up in the same way.
    pub(crate) fn position_try(&self, name: &str) -> Option<&'a [Declaration]> {
        self.named(|r| r.position_try(name))
    }

    fn named<T>(&self, get: impl Fn(&RuleIndex<'a>) -> Option<T>) -> Option<T> {
        self.all()
            .find_map(|(_, r)| get(r))
            .or_else(|| get(&self.sets.document))
    }
}
