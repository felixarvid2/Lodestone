//! Which elements have an id or a name, so that `getElementById` and the named properties of a
//! window do not walk the document for each question.
//!
//! Every element is entered with the names it is given, whatever tree it is in, and stays when
//! it loses one or is freed: an answer is checked against the element. What is out of date is
//! dropped when as much has been entered as was there before.
use std::collections::HashMap;

use super::{Document, ElementData, Namespace, NodeData, NodeId};

/// Fewest entries that are looked through for ones that are out of date.
const MIN_PRUNE: usize = 256;

/// Most elements with one name that are looked at one by one. For more the tree is walked.
const MAX_CHECKED: usize = 64;

/// Longest name that is entered, in bytes: the index keeps a copy, also for a while after the last
/// element lost the name. For a longer one the tree is walked.
const MAX_NAME: usize = 256;

#[derive(Clone, Debug, Default)]
pub(super) struct NameIndex {
    of: HashMap<Box<str>, Vec<NodeId>>,
    entries: usize,
    prune_at: usize,
}

/// The names of an element here: its id, and the `name` of those that a window or a document
/// gives as a property.
fn names(e: &ElementData) -> [Option<&str>; 2] {
    let named = e.namespace == Namespace::Html
        && matches!(&*e.name, "embed" | "form" | "iframe" | "img" | "object");
    let name = named.then(|| e.attr("name")).flatten();
    let id = e.id();
    [id, name.filter(|n| !n.is_empty() && id != Some(n))]
}

impl Document {
    /// Enters the names that `node` has now.
    pub(super) fn enter_names(&mut self, node: NodeId) {
        let Some(e) = self.element(node) else { return };
        if e.attrs.is_empty() || names(e) == [None, None] {
            return;
        }
        if self.named.entries >= self.named.prune_at.max(MIN_PRUNE) {
            let mut named = std::mem::take(&mut self.named);
            named.of.retain(|name, nodes| {
                nodes.sort_unstable();
                nodes.dedup();
                nodes.retain(|&n| self.has_name(n, name));
                !nodes.is_empty()
            });
            named.entries = named.of.values().map(Vec::len).sum();
            named.prune_at = 2 * named.entries;
            self.named = named;
        }
        let NodeData::Element(e) = &self.nodes[node.index()].data else {
            return;
        };
        for name in names(e).into_iter().flatten() {
            if name.len() > MAX_NAME {
                continue;
            }
            match self.named.of.get_mut(name) {
                Some(nodes) if nodes.last() == Some(&node) => continue,
                Some(nodes) => nodes.push(node),
                None => {
                    self.named.of.insert(name.into(), vec![node]);
                }
            }
            self.named.entries += 1;
        }
    }

    fn has_name(&self, node: NodeId, name: &str) -> bool {
        self.element(node)
            .is_some_and(|e| names(e).contains(&Some(name)))
    }

    /// Whether `node` is below `root` and in the same tree: not in a shadow tree or the contents
    /// of a template there.
    fn is_below_in_tree(&self, root: NodeId, node: NodeId) -> bool {
        let mut at = node;
        while let Some(p) = self.get(at).and_then(|n| n.parent) {
            if p == root {
                return true;
            }
            if self.data(p).is_tree_root() {
                return false;
            }
            at = p;
        }
        false
    }

    /// The elements below `root`, in its tree, that `matches` holds for, in tree order. They are
    /// among those with the id or name `name`.
    fn named_below(
        &self,
        root: NodeId,
        name: &str,
        most: usize,
        matches: impl Fn(&ElementData) -> bool,
    ) -> Vec<NodeId> {
        let matches = |n: NodeId| self.element(n).is_some_and(&matches);
        let nodes = match self.named.of.get(name) {
            Some(nodes) => &nodes[..],
            None if name.len() <= MAX_NAME => return Vec::new(),
            None => &[],
        };
        if name.len() <= MAX_NAME && nodes.len() <= MAX_CHECKED {
            let mut found: Vec<NodeId> = nodes
                .iter()
                .copied()
                .filter(|&n| matches(n) && self.is_below_in_tree(root, n))
                .collect();
            found.sort_unstable();
            found.dedup();
            if found.len() <= 1 {
                return found;
            }
        }
        self.tree_descendants(root)
            .filter(|&n| n != root && matches(n))
            .take(most)
            .collect()
    }

    /// The first element with the id `id` below `root`, in its tree (`getElementById`).
    pub fn element_by_id(&self, root: NodeId, id: &str) -> Option<NodeId> {
        self.named_below(root, id, 1, |e| e.id() == Some(id))
            .first()
            .copied()
    }

    /// All those elements, in tree order.
    pub fn elements_by_id(&self, root: NodeId, id: &str) -> Vec<NodeId> {
        self.named_below(root, id, usize::MAX, |e| e.id() == Some(id))
    }

    /// The elements below `root`, in its tree and in tree order, that have the id `name`, or are
    /// an `embed`, `form`, `iframe`, `img` or `object` of that name.
    pub fn elements_named(&self, root: NodeId, name: &str) -> Vec<NodeId> {
        self.named_below(root, name, usize::MAX, |e| names(e).contains(&Some(name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_id(d: &mut Document, parent: NodeId, id: &str) -> NodeId {
        let n = d.create_element("p", vec![]);
        d.set_attribute(n, "id", id);
        d.append_child(parent, n).unwrap();
        n
    }

    #[test]
    fn the_first_in_the_tree_is_found_whatever_changes() {
        let mut d = Document::new();
        let root = d.root();
        let html = d.create_element("html", vec![]);
        d.append_child(root, html).unwrap();
        assert_eq!(d.element_by_id(root, "a"), None);
        let a = with_id(&mut d, html, "a");
        let b = with_id(&mut d, html, "a");
        assert_eq!(d.element_by_id(root, "a"), Some(a));
        assert_eq!(d.element_by_id(a, "a"), None, "only below it");
        // Moved behind the other.
        d.append_child(html, a).unwrap();
        assert_eq!(d.element_by_id(root, "a"), Some(b));
        d.detach(b);
        assert_eq!(d.element_by_id(root, "a"), Some(a));
        d.set_attribute(a, "ID", "b");
        assert_eq!(d.element_by_id(root, "a"), None);
        assert_eq!(d.element_by_id(root, "b"), Some(a));
        d.set_attribute(a, "id", "a");
        assert_eq!(d.element_by_id(root, "a"), Some(a));
        d.remove_attribute(a, "id");
        assert_eq!(d.element_by_id(root, "a"), None);
        d.set_attribute(a, "id", "");
        assert_eq!(d.element_by_id(root, ""), None);
        // In a tree of its own.
        let template = d.create_element("template", vec![]);
        d.append_child(html, template).unwrap();
        let contents = d.create_template_contents();
        d.append_child(template, contents).unwrap();
        let c = with_id(&mut d, contents, "c");
        assert_eq!(d.element_by_id(root, "c"), None);
        assert_eq!(d.element_by_id(contents, "c"), Some(c));
        // Into another document.
        let e = with_id(&mut d, html, "e");
        let mut other = Document::new();
        let taken = other.take_node(&mut d, e).unwrap();
        other.append_child(other.root(), taken).unwrap();
        assert_eq!(other.element_by_id(other.root(), "e"), Some(taken));
        assert_eq!(d.element_by_id(root, "e"), None);
    }

    #[test]
    fn many_elements_of_one_name_and_names_that_are_gone() {
        let mut d = Document::new();
        let root = d.root();
        let html = d.create_element("html", vec![]);
        d.append_child(root, html).unwrap();
        for i in 0..5000 {
            let n = with_id(&mut d, html, &format!("n{i}"));
            assert_eq!(d.element_by_id(root, &format!("n{i}")), Some(n));
            d.detach(n);
            d.collect();
        }
        assert!(d.named.entries <= MIN_PRUNE, "{}", d.named.entries);
        let same: Vec<_> = (0..200).map(|_| with_id(&mut d, html, "x")).collect();
        assert_eq!(d.element_by_id(root, "x"), Some(same[0]));
        assert_eq!(d.elements_named(root, "x"), same);
        // A long name is not kept, and found all the same.
        let long = "y".repeat(MAX_NAME + 1);
        let y = with_id(&mut d, html, &long);
        assert!(!d.named.of.contains_key(&*long));
        assert_eq!(d.element_by_id(root, &long), Some(y));
        assert_eq!(d.elements_by_id(root, &long), [y]);
        let form = d.create_element("form", vec![]);
        d.set_attribute(form, "name", "f");
        let input = d.create_element("input", vec![]);
        d.set_attribute(input, "name", "f");
        d.append_child(html, input).unwrap();
        d.append_child(html, form).unwrap();
        assert_eq!(d.elements_named(root, "f"), [form]);
        assert_eq!(d.element_by_id(root, "f"), None);
    }
}
