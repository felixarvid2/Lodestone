//! Selector queries over a bare [`Document`]: the matching half of `querySelector` and
//! `querySelectorAll` (DOM §4.2.6 "scope-match a selectors string").
//!
//! The selector parser and matcher are the ones the cascade uses, so a query and a style rule
//! agree on what `a > b:not(.c)` selects. Unlike the cascade this runs without a stylesheet,
//! computed styles or layout, only over the DOM:
//!
//! - Everything that reads the DOM works: type, class, id, attribute selectors, combinators,
//!   `:not()`, `:is()`, `:where()`, `:has()`, the structural pseudo-classes, `:root`, `:scope`,
//!   the form-state pseudo-classes (read from attributes and [`lode_dom::forms`] state) and the
//!   interaction states the document records (`:hover`, `:active`, `:focus`, `:focus-within`,
//!   `:focus-visible`).
//! - A selector that ends in a pseudo-element (`p::before`) is valid but selects no element, as
//!   in browsers.
//! - Anything the parser rejects (an unsupported pseudo-class, an undeclared namespace
//!   prefix, a stray token) is an error, never a silent non-match: [`SelectorList::parse`]
//!   returns its message. `*|E`, `|E`, `*|*`, `|*`, `[*|a]` and `[|a]` are valid; a query has
//!   no `@namespace` declarations, so `ns|E` and `[ns|a]` are unknown prefixes. Attribute
//!   namespaces resolve like the cascade's: unprefixed attributes are in no namespace, `xlink`
//!   on HTML, SVG and MathML elements is the XLink namespace, and other prefixes resolve from
//!   `xmlns` declarations under the matcher budget.
//! - `:root` is the element that is a child of the document node, so it matches nothing in a
//!   detached tree; structural pseudo-classes inside a detached tree count positions among the
//!   siblings of that tree. Template contents are a separate fragment: a query never descends
//!   into them and an element inside one has no ancestors above the contents.
//!
//! # Cost
//!
//! One query walks the scope's subtree once and prepares only the elements that have the names a
//! selector ends in, with their ancestors. Positions among siblings are found when a selector asks
//! (a sort of the parent's children by tag name), so it is `O(n)` in the size of the tree, plus the matcher's own bounds (see the `selector` module: the ancestor,
//! sibling, argument and `:has()` budgets). The work budget is [`QUERY_BUDGET_BASE`] plus
//! [`QUERY_BUDGET_PER_NODE`] per node of the document; a query that spends it fails with
//! [`QueryError::BudgetExhausted`] instead of returning a result that depends on where the
//! walk stopped.

use crate::selector::{
    AncestorFilter, ElementInfo, MatchBudget, Selector, SiblingIndex, matches_scoped,
    parse_selector_list,
};
use crate::tokenizer::tokenize;
use lode_dom::{Document, NameFilter, NodeId};

/// Matcher work a query may spend regardless of the document size (ancestor and sibling steps).
pub const QUERY_BUDGET_BASE: u64 = 1 << 24;
/// Matcher work a query may spend per node of the document.
pub const QUERY_BUDGET_PER_NODE: u64 = 256;
/// `:has()` node visits a query may spend regardless of the document size.
const HAS_BUDGET_BASE: u64 = 1 << 22;
/// `:has()` node visits a query may spend per node of the document.
const HAS_BUDGET_PER_NODE: u64 = 64;

/// Why a query gave up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryError {
    /// The matcher's work budget ran out (see the module documentation).
    BudgetExhausted,
}

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the selector query exceeded its work budget")
    }
}

impl std::error::Error for QueryError {}

/// A parsed selector list (`a, b > c`), ready to query a document.
#[derive(Clone, Debug)]
pub struct SelectorList {
    selectors: Vec<Selector>,
}

impl SelectorList {
    /// Parses `text` as a selector list. Any invalid selector invalidates the whole list (the
    /// `querySelector` behaviour, not the forgiving CSS rule behaviour); the error is the
    /// parser's message.
    pub fn parse(text: &str) -> Result<Self, String> {
        let tokens = tokenize(text);
        if tokens
            .iter()
            .all(|t| matches!(t, crate::tokenizer::Token::Whitespace))
        {
            return Err("the selector is empty".into());
        }
        let selectors = parse_selector_list(&tokens)?;
        if selectors.is_empty() {
            return Err("the selector is empty".into());
        }
        Ok(SelectorList { selectors })
    }

    /// The elements below `scope` (exclusive) that match, in document order; only the first
    /// when `first_only`. The selector is matched against the whole tree, so its compounds may
    /// reach ancestors and siblings outside `scope` (`querySelector("div p")` on an element
    /// inside a `div`), and `:scope` is `scope` when it is an element, else the document
    /// element. A stale `scope` selects nothing.
    pub fn select(
        &self,
        doc: &Document,
        scope: NodeId,
        first_only: bool,
    ) -> Result<Vec<NodeId>, QueryError> {
        let nodes = doc.len() as u64;
        self.select_with_budget(
            doc,
            scope,
            first_only,
            QUERY_BUDGET_BASE.saturating_add(QUERY_BUDGET_PER_NODE.saturating_mul(nodes)),
            HAS_BUDGET_BASE.saturating_add(HAS_BUDGET_PER_NODE.saturating_mul(nodes)),
        )
    }

    /// Match the element itself, then (for closest) its element ancestors.
    /// The scoping root remains the receiver for the entire walk.
    pub fn closest(
        &self,
        doc: &Document,
        scope: NodeId,
        ancestors: bool,
    ) -> Result<Option<NodeId>, QueryError> {
        let nodes = doc.len() as u64;
        let steps = QUERY_BUDGET_BASE.saturating_add(QUERY_BUDGET_PER_NODE.saturating_mul(nodes));
        let has = HAS_BUDGET_BASE.saturating_add(HAS_BUDGET_PER_NODE.saturating_mul(nodes));
        Ok(self
            .search(doc, scope, Some(ancestors), true, (steps, has))?
            .first()
            .copied())
    }

    /// [`SelectorList::select`] with explicit matcher and `:has()` budgets.
    fn select_with_budget(
        &self,
        doc: &Document,
        scope: NodeId,
        first_only: bool,
        steps: u64,
        has_steps: u64,
    ) -> Result<Vec<NodeId>, QueryError> {
        self.search(doc, scope, None, first_only, (steps, has_steps))
    }

    fn search(
        &self,
        doc: &Document,
        scope: NodeId,
        up: Option<bool>,
        first_only: bool,
        (steps, has_steps): (u64, u64),
    ) -> Result<Vec<NodeId>, QueryError> {
        let live: Vec<&Selector> = self
            .selectors
            .iter()
            .filter(|s| s.pseudo_element.is_none())
            .collect();
        let mut out = Vec::new();
        if live.is_empty() || doc.get(scope).is_none() {
            return Ok(out);
        }
        // The document knows which elements have an id.
        let ids = match &live[..] {
            [s] => s.rightmost().first_id(),
            _ => None,
        };
        let asked: Vec<NameFilter> = live.iter().map(|s| s.rightmost().asked_names()).collect();
        let mut parts = live.iter().map(|s| (s.rightmost(), s.parts.len()));
        if parts.all(|(c, len)| len == 1 && c.is_plain()) {
            let test = |node: NodeId| {
                let names = doc.names_of(node);
                live.iter().zip(&asked).any(|(s, &asked)| {
                    names.may_have(asked)
                        && doc
                            .element(node)
                            .is_some_and(|data| s.rightmost().matches_plain(data))
                })
            };
            return Ok(search_plain(doc, scope, up, first_only, ids, test));
        }
        let top = doc.tree_root(scope);
        let sibling_index = SiblingIndex::build_under(doc, top);
        let mut budget = MatchBudget::new(steps).with_has_budget(has_steps);
        let scope_el = doc.element(scope).map(|_| scope);

        // A walk over the tree asks often enough to pay for a filter.
        let filter = match (up, ids) {
            (None, None) => AncestorFilter::default(),
            _ => AncestorFilter::open(),
        };
        let mut path = Path::new(doc, &sibling_index, filter);
        path.open_from(scope);
        let mut test = |path: &mut Path<'_>| {
            let Some(&(node, data)) = path.open.last() else {
                return Ok(false);
            };
            let names = doc.names_of(node);
            let mut candidates = live
                .iter()
                .zip(&asked)
                .filter(|(s, asked)| names.may_have(**asked) && s.rightmost().names_match(data))
                .map(|(s, _)| s)
                .peekable();
            if candidates.peek().is_none() {
                return Ok(false);
            }
            path.prepare();
            let hit = candidates
                .any(|s| matches_scoped(s, &path.infos, &path.filter, &mut budget, scope_el));
            if budget.exhausted() {
                return Err(QueryError::BudgetExhausted);
            }
            Ok(hit)
        };

        if let Some(ancestors) = up {
            while let Some(&(node, _)) = path.open.last() {
                if test(&mut path)? {
                    out.push(node);
                    break;
                }
                if !ancestors {
                    break;
                }
                path.leave();
            }
            return Ok(out);
        }
        if let Some(id) = ids {
            for node in doc.elements_by_id(scope, id) {
                let mut path = Path::new(doc, &sibling_index, AncestorFilter::open());
                path.open_from(node);
                if test(&mut path)? {
                    out.push(node);
                    if first_only {
                        break;
                    }
                }
            }
            return Ok(out);
        }
        let mut cur = advance(doc, scope, scope);
        while let Some(node) = cur {
            if let Some(data) = doc.element(node) {
                let parent = doc.node(node).parent();
                // Leave the elements whose subtrees are finished: afterwards `path` holds
                // exactly the element ancestors of `node`.
                while path.open.last().is_some_and(|t| Some(t.0) != parent) {
                    path.leave();
                }
                path.open.push((node, data));
                if test(&mut path)? {
                    out.push(node);
                    if first_only {
                        break;
                    }
                }
            }
            cur = advance(doc, node, scope);
        }
        Ok(out)
    }
}

/// [`SelectorList::search`] when `hit` answers from the element alone. `id` is one that every
/// match has.
fn search_plain(
    doc: &Document,
    scope: NodeId,
    up: Option<bool>,
    first_only: bool,
    id: Option<&str>,
    hit: impl Fn(NodeId) -> bool,
) -> Vec<NodeId> {
    let limit = if first_only { 1 } else { usize::MAX };
    if let Some(ancestors) = up {
        return std::iter::successors(Some(scope), |&n| doc.node(n).parent())
            .take_while(|&n| doc.element(n).is_some())
            .take(if ancestors { usize::MAX } else { 1 })
            .find(|&n| hit(n))
            .into_iter()
            .collect();
    }
    if let Some(id) = id {
        return doc
            .elements_by_id(scope, id)
            .into_iter()
            .filter(|&n| hit(n))
            .take(limit)
            .collect();
    }
    std::iter::successors(advance(doc, scope, scope), |&n| advance(doc, n, scope))
        .filter(|&n| hit(n))
        .take(limit)
        .collect()
}

/// An element with its element ancestors, from the top. They are prepared for matching only when
/// a selector may match the element: most elements a query walks over are turned down by a name.
struct Path<'a> {
    doc: &'a Document,
    sibling_index: &'a SiblingIndex,
    open: Vec<(NodeId, &'a lode_dom::ElementData)>,
    /// The first elements of `open`, prepared.
    infos: Vec<ElementInfo<'a>>,
    /// Has the first `filtered` elements of `infos`.
    filter: AncestorFilter,
    filtered: usize,
}

impl<'a> Path<'a> {
    fn new(doc: &'a Document, sibling_index: &'a SiblingIndex, filter: AncestorFilter) -> Self {
        Path {
            doc,
            sibling_index,
            open: Vec::new(),
            infos: Vec::new(),
            filter,
            filtered: 0,
        }
    }

    /// Makes `open` the element `node` with its element ancestors: the chain ends at the first
    /// node that is not an element (the document, template contents or a shadow root).
    fn open_from(&mut self, node: NodeId) {
        let mut at = Some(node);
        while let Some((node, data)) = at.and_then(|a| Some((a, self.doc.element(a)?))) {
            self.open.push((node, data));
            at = self.doc.node(node).parent();
        }
        self.open.reverse();
    }

    /// Makes `infos` all of `open`, and `filter` all but the last.
    fn prepare(&mut self) {
        for &(node, data) in &self.open[self.infos.len()..] {
            let parent_lang = self.infos.last().and_then(|p| p.lang());
            self.infos.push(ElementInfo::new(
                self.doc,
                node,
                data,
                self.sibling_index,
                parent_lang,
            ));
        }
        let above = self.infos.len().saturating_sub(1);
        while self.filtered > above {
            self.filtered -= 1;
            self.filter.remove_all(&self.infos[self.filtered].hashes);
        }
        for info in &self.infos[self.filtered..above] {
            self.filter.insert_all(&info.hashes);
        }
        self.filtered = above;
    }

    /// Goes from the last element to its parent.
    fn leave(&mut self) {
        self.open.pop();
        if self.infos.len() > self.open.len()
            && let Some(done) = self.infos.pop()
            && self.filtered > self.infos.len()
        {
            self.filter.remove_all(&done.hashes);
            self.filtered = self.infos.len();
        }
    }
}

/// The node after `cur` in pre-order below `scope`, not descending into template contents and
/// shadow trees.
fn advance(doc: &Document, cur: NodeId, scope: NodeId) -> Option<NodeId> {
    let n = doc.node(cur);
    if (cur == scope || !n.data().is_tree_root())
        && let Some(c) = n.first_child()
    {
        return Some(c);
    }
    let mut at = cur;
    loop {
        if at == scope {
            return None;
        }
        let a = doc.node(at);
        if let Some(s) = a.next_sibling() {
            return Some(s);
        }
        at = a.parent()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_dom::Attribute;

    /// `<html><body><div id=m class="a b"><p id=p1 class=t>x<span id=s></span></p><p id=p2></p>
    /// <ul><li id=l1></li><li id=l2 class=t></li><li id=l3></li></ul></div><div id=o></div></body></html>`
    fn doc() -> Document {
        let mut d = Document::new();
        let root = d.root();
        let el = |d: &mut Document, n: &str, attrs: &[(&str, &str)]| {
            d.create_element(
                n,
                attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect(),
            )
        };
        let html = el(&mut d, "html", &[]);
        d.append_child(root, html).unwrap();
        let body = el(&mut d, "body", &[]);
        d.append_child(html, body).unwrap();
        let m = el(&mut d, "div", &[("id", "m"), ("class", "a b")]);
        d.append_child(body, m).unwrap();
        let p1 = el(&mut d, "p", &[("id", "p1"), ("class", "t")]);
        d.append_child(m, p1).unwrap();
        d.append_text(p1, "x");
        let s = el(&mut d, "span", &[("id", "s")]);
        d.append_child(p1, s).unwrap();
        let p2 = el(&mut d, "p", &[("id", "p2")]);
        d.append_child(m, p2).unwrap();
        let ul = el(&mut d, "ul", &[]);
        d.append_child(m, ul).unwrap();
        for (id, class) in [("l1", ""), ("l2", "t"), ("l3", "")] {
            let attrs: Vec<(&str, &str)> = if class.is_empty() {
                vec![("id", id)]
            } else {
                vec![("id", id), ("class", class)]
            };
            let li = el(&mut d, "li", &attrs);
            d.append_child(ul, li).unwrap();
        }
        let o = el(&mut d, "div", &[("id", "o")]);
        d.append_child(body, o).unwrap();
        d
    }

    fn id_of(d: &Document, n: NodeId) -> String {
        d.element(n).and_then(|e| e.id()).unwrap_or("").to_string()
    }

    fn q(d: &Document, scope: NodeId, sel: &str) -> Vec<String> {
        SelectorList::parse(sel)
            .unwrap()
            .select(d, scope, false)
            .unwrap()
            .into_iter()
            .map(|n| id_of(d, n))
            .collect()
    }

    fn by_id(d: &Document, id: &str) -> NodeId {
        d.descendants(d.root())
            .find(|&n| d.element(n).is_some_and(|e| e.id() == Some(id)))
            .unwrap()
    }

    #[test]
    fn empty_ignores_comments_and_zero_length_text_but_counts_whitespace() {
        let mut d = doc();
        let p = by_id(&d, "p2");
        let comment = d.create_comment("ignored");
        let text = d.create_text("");
        d.append_child(p, comment).unwrap();
        d.append_child(p, text).unwrap();
        assert_eq!(q(&d, d.root(), "p:EMPTY"), ["p2"]);
        assert_eq!(q(&d, d.root(), "div:has(> p:empty)"), ["m"]);
        assert!(d.set_text(text, " "));
        assert!(q(&d, d.root(), "p:empty").is_empty());
        assert!(d.set_text(text, ""));
        let child = d.create_element("i", vec![]);
        d.append_child(p, child).unwrap();
        assert!(q(&d, d.root(), "p:empty").is_empty());
        assert!(SelectorList::parse(":empty()").is_err());
    }

    #[test]
    fn simple_and_combinator_selectors() {
        let d = doc();
        let r = d.root();
        assert_eq!(q(&d, r, "p"), ["p1", "p2"]);
        assert_eq!(q(&d, r, ".t"), ["p1", "l2"]);
        assert_eq!(q(&d, r, "div > p"), ["p1", "p2"]);
        assert_eq!(q(&d, r, "div span"), ["s"]);
        assert_eq!(q(&d, r, "p + ul"), [""]);
        assert_eq!(q(&d, r, "p ~ ul li"), ["l1", "l2", "l3"]);
        assert_eq!(q(&d, r, "li:nth-child(2)"), ["l2"]);
        assert_eq!(q(&d, r, "li:not(.t)"), ["l1", "l3"]);
        assert_eq!(q(&d, r, "[id^=l]"), ["l1", "l2", "l3"]);
        assert_eq!(q(&d, r, "p, li.t"), ["p1", "p2", "l2"]);
        assert_eq!(q(&d, r, "html"), [""]);
        assert_eq!(q(&d, r, ":root > body > #o"), ["o"]);
        assert_eq!(q(&d, r, "div:has(> ul)"), ["m"]);
    }

    /// What `select` finds, with every element prepared together with all of its ancestors.
    fn prepared(d: &Document, scope: NodeId, sel: &str) -> Vec<NodeId> {
        let list = SelectorList::parse(sel).unwrap();
        let index = SiblingIndex::build(d);
        let below = |n: NodeId| std::iter::successors(d.node(n).parent(), |&a| d.node(a).parent());
        d.descendants(d.root())
            .filter(|&n| d.element(n).is_some() && below(n).any(|a| a == scope))
            .filter(|&n| {
                let mut chain: Vec<NodeId> = below(n).filter(|&a| d.element(a).is_some()).collect();
                chain.reverse();
                let mut filter = AncestorFilter::default();
                let mut path: Vec<ElementInfo<'_>> = Vec::new();
                for a in chain.into_iter().chain([n]) {
                    if let Some(above) = path.last() {
                        filter.insert_all(&above.hashes);
                    }
                    let lang = path.last().and_then(|p| p.lang());
                    path.push(ElementInfo::new(d, a, d.element(a).unwrap(), &index, lang));
                }
                let mut budget = MatchBudget::new(1 << 24).with_has_budget(1 << 24);
                let scope = d.element(scope).map(|_| scope);
                list.selectors
                    .iter()
                    .any(|s| matches_scoped(s, &path, &filter, &mut budget, scope))
            })
            .collect()
    }

    #[test]
    fn elements_passed_over_by_name_are_the_ones_that_cannot_match() {
        let mut d = Document::new();
        let mut nodes = vec![d.root()];
        let mut seed = 7u32;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % n
        };
        for i in 0..160 {
            // Deep in places, so that paths are prepared, left and prepared again.
            let parent = if i == 0 {
                0
            } else {
                nodes.len() - 1 - next(nodes.len().min(6)).min(nodes.len() - 2)
            };
            let mut attrs = Vec::new();
            if next(3) == 0 {
                attrs.push(Attribute::new("id", ["x", "y", "Z"][next(3)]));
            }
            if next(2) == 0 {
                attrs.push(Attribute::new("class", ["a", "b a", "c  b", ""][next(4)]));
            }
            if next(4) == 0 {
                attrs.push(Attribute::new("lang", ["sv", "en-GB"][next(2)]));
            }
            if next(4) == 0 {
                attrs.push(Attribute::new("data-k", ["1", "2 3"][next(2)]));
            }
            let el = d.create_element(["div", "p", "li"][next(3)], attrs);
            d.append_child(nodes[parent], el).unwrap();
            nodes.push(el);
        }
        for sel in [
            "p",
            "*",
            ".a",
            "#x",
            "#x.a, li",
            "div .b",
            "div > .a.b",
            ".a .b .c",
            "[data-k~='3'] p",
            "[DATA-K]",
            "p + .a",
            "li ~ #y",
            ":scope > *",
            ":scope .a",
            ":not(.a)",
            ":is(#x, .c) :where(p, li)",
            "li:nth-of-type(2n+1)",
            "div:has(> .a)",
            ":root",
            ":lang(sv)",
            "p:lang(en)",
            ".a:first-child",
            "p:empty",
        ] {
            let list = SelectorList::parse(sel).unwrap();
            for &scope in nodes.iter().step_by(9) {
                let expected = prepared(&d, scope, sel);
                assert_eq!(list.select(&d, scope, false).unwrap(), expected, "{sel}");
                let first = list.select(&d, scope, true).unwrap();
                assert_eq!(
                    first.as_slice(),
                    &expected[..expected.len().min(1)],
                    "{sel}"
                );
            }
            if sel.contains(":scope") {
                continue;
            }
            let all = prepared(&d, d.root(), sel);
            for &n in &nodes[1..] {
                let own = list.closest(&d, n, false).unwrap();
                assert_eq!(own.is_some(), all.contains(&n), "{sel}");
                let up = std::iter::successors(Some(n), |&a| d.node(a).parent())
                    .find(|a| all.contains(a));
                assert_eq!(list.closest(&d, n, true).unwrap(), up, "{sel}");
            }
        }
    }

    #[test]
    fn scope_excludes_itself_but_matches_outer_context() {
        let d = doc();
        let m = by_id(&d, "m");
        assert_eq!(q(&d, m, "div"), Vec::<String>::new());
        assert_eq!(q(&d, m, "body > div > p"), ["p1", "p2"], "ancestors count");
        assert_eq!(q(&d, m, ":scope > p"), ["p1", "p2"]);
        assert_eq!(q(&d, m, ":scope > span"), Vec::<String>::new());
        assert_eq!(q(&d, m, ":scope span"), ["s"]);
        // On the document `:scope` is the document element.
        assert_eq!(q(&d, d.root(), ":scope"), [""]);
        let first = SelectorList::parse("li")
            .unwrap()
            .select(&d, m, true)
            .unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(id_of(&d, first[0]), "l1");
    }

    #[test]
    fn invalid_selectors_are_errors() {
        for bad in [
            "",
            "   ",
            "p >",
            "> p",
            "p,",
            ",p",
            "p::nope",
            ":hover-ish",
            "a|b",
            "[",
            "p:nth-child(",
            "#",
            ".",
            "p q:",
            "@x",
        ] {
            assert!(SelectorList::parse(bad).is_err(), "{bad:?} must not parse");
        }
    }

    #[test]
    fn pseudo_elements_select_nothing() {
        let d = doc();
        assert_eq!(q(&d, d.root(), "p::before"), Vec::<String>::new());
        assert_eq!(q(&d, d.root(), "input::placeholder"), Vec::<String>::new());
        assert_eq!(q(&d, d.root(), "p::before, li.t"), ["l2"]);
    }

    #[test]
    fn detached_trees_and_template_contents() {
        let mut d = doc();
        let a = d.create_element("div", vec![]);
        let b = d.create_element("p", vec![Attribute::new("id", "dp")]);
        let c = d.create_element("p", vec![Attribute::new("id", "dq")]);
        d.append_child(a, b).unwrap();
        d.append_child(a, c).unwrap();
        assert_eq!(q(&d, a, "p"), ["dp", "dq"]);
        assert_eq!(q(&d, a, "p:last-child"), ["dq"]);
        assert_eq!(q(&d, a, "div > p:nth-child(1)"), ["dp"]);
        assert_eq!(q(&d, a, ":root p"), Vec::<String>::new());
        // Template contents are never entered.
        let t = d.create_element("template", vec![]);
        let tc = d.create_template_contents();
        d.append_child(t, tc).unwrap();
        let inner = d.create_element("p", vec![Attribute::new("id", "in")]);
        d.append_child(tc, inner).unwrap();
        let body = by_id(&d, "o");
        d.append_child(body, t).unwrap();
        assert!(!q(&d, d.root(), "p").contains(&"in".to_string()));
        assert_eq!(
            q(&d, tc, "p"),
            ["in"],
            "a query rooted in the contents works"
        );
        // A stale scope selects nothing.
        let gone = d.create_element("i", vec![]);
        d.collect();
        assert!(d.get(gone).is_none());
        assert_eq!(q(&d, gone, "*"), Vec::<String>::new());
    }

    #[test]
    fn interaction_state_is_read_from_the_document() {
        let mut d = doc();
        let p2 = by_id(&d, "p2");
        assert_eq!(q(&d, d.root(), "p:hover"), Vec::<String>::new());
        d.set_hover(Some(p2));
        assert_eq!(q(&d, d.root(), "p:hover"), ["p2"]);
    }

    #[test]
    fn budget_exhaustion_is_an_error_not_a_wrong_answer() {
        // A deep chain of divs and a selector that walks the ancestors for every element.
        let mut d = Document::new();
        let root = d.root();
        let mut parent = root;
        for _ in 0..400 {
            let e = d.create_element("div", vec![]);
            d.append_child(parent, e).unwrap();
            parent = e;
        }
        let list = SelectorList::parse("div div div div div div div div p").unwrap();
        // The default budget is plenty for 400 nodes: no error and no match.
        assert_eq!(list.select(&d, root, false), Ok(vec![]));
        let hit = SelectorList::parse("div div div div div div div div div").unwrap();
        assert_eq!(hit.select(&d, root, true).map(|v| v.len()), Ok(1));
        // A tiny budget is an error, not a shorter result.
        assert_eq!(
            hit.select_with_budget(&d, root, false, 50, 50),
            Err(QueryError::BudgetExhausted)
        );
        assert_eq!(
            SelectorList::parse("div:has(div div div)")
                .unwrap()
                .select_with_budget(&d, root, false, u64::MAX, 20),
            Err(QueryError::BudgetExhausted)
        );
        assert!(QueryError::BudgetExhausted.to_string().contains("budget"));
    }
}
