//! Explicit ARIA element references are weak. Author attributes and
//! ElementInternals defaults use independent slots on the same element.
use super::{Document, NodeId};
use std::collections::HashMap;

pub const MAX_ARIA_REFERENCES: usize = 256;
const NAMES: [&str; 8] = [
    "aria-activedescendant",
    "aria-controls",
    "aria-describedby",
    "aria-details",
    "aria-errormessage",
    "aria-flowto",
    "aria-labelledby",
    "aria-owns",
];

#[derive(Debug, Clone, Default)]
pub(super) struct References(HashMap<NodeId, Vec<Entry>>);

#[derive(Debug, Clone)]
struct Entry {
    name: &'static str,
    internal: bool,
    targets: Box<[NodeId]>,
}

impl References {
    pub(super) fn clear(&mut self, source: NodeId, name: &str, internal: bool) {
        if self.0.is_empty() || !name.starts_with("aria-") {
            return;
        }
        if let Some(entries) = self.0.get_mut(&source) {
            entries.retain(|e| e.name != name || e.internal != internal);
            if entries.is_empty() {
                self.0.remove(&source);
            }
        }
    }

    pub(super) fn forget(&mut self, source: NodeId) {
        self.0.remove(&source);
    }
}

impl Document {
    /// Store the explicit list after the empty attribute has been written.
    /// Empty lists clear the slot. There are at most eight names per kind.
    pub fn set_aria_references(
        &mut self,
        source: NodeId,
        name: &str,
        internal: bool,
        targets: Vec<NodeId>,
    ) {
        let Some(name) = NAMES.iter().copied().find(|&n| n == name) else {
            return;
        };
        if targets.len() > MAX_ARIA_REFERENCES || self.element(source).is_none() {
            return;
        }
        self.aria.clear(source, name, internal);
        if !targets.is_empty()
            && (internal || self.element(source).and_then(|e| e.attr(name)) == Some(""))
        {
            self.aria.0.entry(source).or_default().push(Entry {
                name,
                internal,
                targets: targets.into_boxed_slice(),
            });
        }
    }

    /// Check the whole generational ID and current tree scope on every
    /// read. Moving a target out of scope can temporarily hide it.
    pub fn aria_references(&self, source: NodeId, name: &str, internal: bool) -> Vec<NodeId> {
        let Some(entry) = self.aria.0.get(&source).and_then(|list| {
            list.iter()
                .find(|e| e.name == name && e.internal == internal)
        }) else {
            return Vec::new();
        };
        let root = |n| self.ancestors(n).last().unwrap_or(n);
        let scope = root(source);
        entry
            .targets
            .iter()
            .copied()
            .filter(|&n| self.element(n).is_some() && root(n) == scope)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collecting_targets_and_sources_and_reusing_slots() {
        let mut d = Document::new();
        let source = d.create_element("div", vec![]);
        let target = d.create_element("b", vec![]);
        let name = "aria-controls";
        d.append_child(d.root(), source).unwrap();
        d.append_child(source, target).unwrap();
        d.set_attribute(source, name, "");
        d.set_aria_references(source, name, false, vec![target]);
        d.set_aria_references(source, name, true, vec![target]);
        d.set_attribute(source, name, "");
        assert!(d.aria_references(source, name, false).is_empty());
        assert_eq!(d.aria_references(source, name, true), [target]);
        d.detach(target);
        d.collect();
        let next = d.create_element("b", vec![]);
        assert_eq!(next.index(), target.index());
        assert_ne!(next, target);
        d.append_child(source, next).unwrap();
        assert!(d.aria_references(source, name, true).is_empty());
        d.detach(source);
        d.collect();
        assert!(d.aria.0.is_empty());
    }
}
