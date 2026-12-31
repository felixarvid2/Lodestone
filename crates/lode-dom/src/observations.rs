//! The observer side of the mutation log. Consumers can drain it independently
//! of restyling, even during parsing, when style invalidation is disabled.
use super::{Attribute, Document, Mutation, Namespace, NodeId};

const MAX_RECORDS: usize = 65_536;
const MAX_BYTES: usize = 64 << 20;
const MAX_DEPTH: usize = 1024;

#[derive(Clone, Debug, Default)]
pub(super) struct ObservationLog {
    records: Vec<Observation>,
    bytes: usize,
}

/// A change with its context at the instant it happened. The node may have
/// moved again by the time the observer reads this record.
#[derive(Clone, Debug)]
pub struct Observation {
    pub mutation: Mutation,
    /// Captured at mutation time, including on removal. The observer's
    /// attribute mutation carries the case-sensitive local name.
    pub attribute_namespace: Option<String>,
    pub ancestors: Vec<NodeId>,
    pub old_value: Option<String>,
    /// Exact UTF-16 old data when the text had unpaired surrogates; `old_value` holds its
    /// U+FFFD view.
    pub old_utf16: Option<Box<[u16]>>,
    pub previous_sibling: Option<NodeId>,
    pub next_sibling: Option<NodeId>,
}

/// Renderer invalidation uses a folded qualified name. DOM observers need
/// the original expanded name, even if a different attribute now occupies
/// the same slot. Only take this copy when a document has observers.
pub(super) struct AttributeName {
    local: String,
    namespace: Option<String>,
}

impl AttributeName {
    pub(super) fn capture(a: &Attribute, element: Namespace) -> Self {
        // The HTML parser stores the adjusted foreign attributes compactly.
        // An explicitly stored XML or script namespace takes precedence.
        let namespace = a
            .namespace
            .as_deref()
            .or_else(|| match a.prefix.as_deref() {
                Some("xml") => Some("http://www.w3.org/XML/1998/namespace"),
                Some("xmlns") => Some("http://www.w3.org/2000/xmlns/"),
                Some("xlink") if element != Namespace::Xml => Some("http://www.w3.org/1999/xlink"),
                None if a.name == "xmlns" && element != Namespace::Html => {
                    Some("http://www.w3.org/2000/xmlns/")
                }
                _ => None,
            });
        Self {
            local: a.name.clone(),
            namespace: namespace.map(str::to_owned),
        }
    }
}

impl Observation {
    pub fn target(&self) -> NodeId {
        match self.mutation {
            Mutation::Attribute { node, .. }
            | Mutation::Text { node }
            | Mutation::Canvas { node }
            | Mutation::TopLayer { node }
            | Mutation::Editing { node }
            | Mutation::DesignMode { node }
            | Mutation::Fonts { node }
            | Mutation::Sheets { node }
            | Mutation::Motion { node }
            | Mutation::Smil { node }
            | Mutation::State { node, .. } => node,
            Mutation::Children { parent, .. } => parent,
        }
    }
}

impl Document {
    /// Capture extra information only while there are registrations. Turning
    /// observation off also releases any undelivered changes.
    pub fn set_observing(&mut self, enabled: bool) {
        if enabled {
            self.log.observations.get_or_insert_with(Default::default);
        } else {
            self.log.observations = None;
        }
    }

    pub fn has_observations(&self) -> bool {
        self.observation_start() != 0
    }

    /// Take the changes kept (see [`MAX_RECORDS`]) without draining the style log.
    pub fn take_observations(&mut self) -> Vec<Observation> {
        self.log.observations.as_mut().map_or_else(Vec::new, |log| {
            log.bytes = 0;
            std::mem::take(&mut log.records)
        })
    }

    /// Mark the start of a compound replacement such as setting textContent.
    pub fn observation_start(&self) -> usize {
        self.log
            .observations
            .as_ref()
            .map_or(0, |log| log.records.len())
    }

    /// Combine the child changes of a single replace-all or replace-child step.
    /// The caller specifies the two siblings outside the affected range.
    pub fn finish_replacement(
        &mut self,
        start: usize,
        parent: NodeId,
        previous: Option<NodeId>,
        next: Option<NodeId>,
    ) {
        let Some(log) = self.log.observations.as_mut() else {
            return;
        };
        let mut combined = None::<Observation>;
        if start >= log.records.len() {
            return;
        }
        for mut item in log.records.split_off(start) {
            if !matches!(item.mutation, Mutation::Children {parent: p, ..} if p == parent) {
                // Descendants assembled while importing a fragment were created off-tree.
                continue;
            }
            if let Some(first) = &mut combined {
                if let (
                    Mutation::Children { added, removed, .. },
                    Mutation::Children {
                        added: a,
                        removed: r,
                        ..
                    },
                ) = (&mut first.mutation, item.mutation)
                {
                    added.extend(a);
                    removed.extend(r);
                }
            } else {
                item.previous_sibling = previous;
                item.next_sibling = next;
                combined = Some(item);
            }
        }
        if let Some(item) = combined {
            log.records.push(item);
        }
    }

    pub(super) fn observe_change(
        &mut self,
        change: &Mutation,
        old: Option<&str>,
        old_utf16: Option<&[u16]>,
        previous: Option<NodeId>,
        next: Option<NodeId>,
        attribute: Option<AttributeName>,
    ) {
        let Some(log) = &self.log.observations else {
            return;
        };
        if log.records.len() >= MAX_RECORDS {
            return;
        }
        let (target, extra) = match change {
            Mutation::Attribute { node, name } => (
                *node,
                attribute.as_ref().map_or_else(
                    || name.len(),
                    |a| a.local.len() + a.namespace.as_ref().map_or(0, String::len),
                ),
            ),
            Mutation::Text { node } => (*node, 0),
            Mutation::Children {
                parent,
                added,
                removed,
                ..
            } => (*parent, (added.len() + removed.len()) * size_of::<NodeId>()),
            Mutation::Canvas { .. }
            | Mutation::TopLayer { .. }
            | Mutation::Editing { .. }
            | Mutation::DesignMode { .. }
            | Mutation::Fonts { .. }
            | Mutation::Sheets { .. }
            | Mutation::Motion { .. }
            | Mutation::Smil { .. }
            | Mutation::State { .. } => return,
        };
        let bytes = log.bytes + extra + old.map_or(0, str::len);
        let bytes = bytes + old_utf16.map_or(0, |units| units.len() * 2);
        if bytes > MAX_BYTES {
            return;
        }
        // The link owning template contents or a shadow root is internal, not part of the DOM tree.
        let fragment = |n| self.data(n).is_tree_root();
        if let Mutation::Children { added, removed, .. } = change
            && added.iter().chain(removed).copied().any(fragment)
        {
            return;
        }
        let mut ancestors = Vec::new();
        if !fragment(target) {
            for n in self.ancestors(target).take(MAX_DEPTH) {
                ancestors.push(n);
                if fragment(n) {
                    break;
                }
            }
        }
        let previous = previous.filter(|&n| !fragment(n));
        let next = next.filter(|&n| !fragment(n));
        let bytes = bytes + size_of_val(ancestors.as_slice());
        if bytes > MAX_BYTES {
            return;
        }
        if let Some(log) = self.log.observations.as_mut() {
            log.bytes = bytes;
            let (mutation, attribute_namespace) = match attribute {
                Some(a) => (
                    Mutation::Attribute {
                        node: target,
                        name: a.local,
                    },
                    a.namespace,
                ),
                None => (change.clone(), None),
            };
            log.records.push(Observation {
                mutation,
                attribute_namespace,
                ancestors,
                old_value: old.map(str::to_owned),
                old_utf16: old_utf16.map(|units| units.to_vec().into_boxed_slice()),
                previous_sibling: previous,
                next_sibling: next,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captures_before_moves_and_leaves_invalidation_alone() {
        let mut doc = Document::new();
        let root = doc.root();
        let a = doc.create_text("first");
        let b = doc.create_text("second");
        doc.append_child(root, a).unwrap();
        doc.append_child(root, b).unwrap();
        doc.set_observing(true);
        doc.append_text_data(a, "!");
        doc.enable_mutation_log();
        doc.detach(a);
        assert_eq!(doc.take_mutations().records.len(), 1);
        assert_eq!(doc.collect(), 0);
        let changes = doc.take_observations();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].old_value.as_deref(), Some("first"));
        assert_eq!(changes[0].ancestors, [root]);
        assert_eq!(changes[1].next_sibling, Some(b));
        assert_eq!(doc.collect(), 1);
        for i in 0..MAX_RECORDS.max(doc.mutation_log_cap()) + 2 {
            doc.set_text(b, i.to_string());
        }
        assert_eq!(doc.take_observations().len(), MAX_RECORDS);
        // The log of the renderer keeps what changed once.
        assert!(doc.take_mutations().records.len() <= doc.mutation_log_cap());
        doc.set_text(b, "last");
        assert_eq!(doc.take_observations().len(), 1);
        assert!(doc.has_pending_mutations());
        doc.set_observing(false);
        doc.set_text(b, "ignored");
        assert!(!doc.has_observations());
    }
}
