//! Ordered top layer shared by selector matching, layout, focus and hit testing.
use super::{Document, Mutation, NodeId};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Modal,
    Auto,
    Manual,
    Fullscreen,
}
/// The element-reference attributes of command buttons and popover invokers.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum InvokerTarget {
    Command,
    Popover,
}
impl InvokerTarget {
    pub fn attribute(self) -> &'static str {
        match self {
            Self::Command => "commandfor",
            Self::Popover => "popovertarget",
        }
    }
}
impl Document {
    pub(super) fn clear_invoker_attribute(&mut self, node: NodeId, name: &str) {
        if self.invoker_targets.is_empty() {
            return;
        }
        let kind = match name {
            "commandfor" => InvokerTarget::Command,
            "popovertarget" => InvokerTarget::Popover,
            _ => return,
        };
        self.invoker_targets.remove(&(node, kind));
    }
    pub(super) fn forget_invoker(&mut self, node: NodeId) {
        if !self.invoker_targets.is_empty() {
            self.invoker_targets.remove(&(node, InvokerTarget::Command));
            self.invoker_targets.remove(&(node, InvokerTarget::Popover));
        }
    }

    /// Remember a weak element reference immediately after the empty attribute
    /// has been written. Scope is rechecked on every lookup, including after moves.
    pub fn remember_invoker_target(&mut self, node: NodeId, kind: InvokerTarget, target: NodeId) {
        if self.element(target).is_some()
            && self
                .element(node)
                .is_some_and(|e| e.attr(kind.attribute()) == Some(""))
        {
            self.invoker_targets.insert((node, kind), target);
        }
    }
    /// Resolve IDs in the source tree, not necessarily the page document.
    pub fn invoker_target(&self, node: NodeId, kind: InvokerTarget, scan: usize) -> Option<NodeId> {
        let value = self.element(node)?.attr(kind.attribute())?;
        let scope = self.ancestors(node).last().unwrap_or(node);
        if value.is_empty() {
            let target = *self.invoker_targets.get(&(node, kind))?;
            self.element(target)?;
            return (self.ancestors(target).last().unwrap_or(target) == scope).then_some(target);
        }
        self.descendants(scope)
            .take(scan)
            .find(|&id| self.element(id).is_some_and(|e| e.id() == Some(value)))
    }
    pub fn top_layer(&self) -> &[(NodeId, Layer)] {
        &self.layers
    }
    pub fn layer(&self, id: NodeId) -> Option<Layer> {
        self.layers.iter().find(|(n, _)| *n == id).map(|p| p.1)
    }
    pub fn modal(&self) -> Option<NodeId> {
        self.layers
            .iter()
            .rev()
            .find(|(_, k)| *k == Layer::Modal)
            .map(|p| p.0)
    }
    pub fn inert(&self, id: NodeId) -> bool {
        if std::iter::once(id)
            .chain(self.ancestors(id))
            .any(|n| self.element(n).is_some_and(|e| e.attr("inert").is_some()))
        {
            return true;
        }
        for &(root, kind) in self.layers.iter().rev() {
            if self.is_inclusive_ancestor(root, id) {
                return false;
            }
            if kind == Layer::Modal {
                return true;
            }
        }
        false
    }
    pub fn set_layer(&mut self, id: NodeId, value: Option<Layer>) -> bool {
        if self.layer(id) == value {
            return true;
        }
        if value.is_some()
            && (self.layers.len() >= 32 || !self.is_inclusive_ancestor(self.root(), id))
        {
            return false;
        }
        self.layers.retain(|(n, _)| *n != id);
        if let Some(kind) = value {
            self.layers.push((id, kind))
        }
        self.record(Mutation::TopLayer { node: id });
        true
    }
    pub(super) fn drop_layers_under(&mut self, id: NodeId) {
        if self.layers.is_empty() {
            return;
        }
        let mut layers = std::mem::take(&mut self.layers);
        let len = layers.len();
        layers.retain(|(n, _)| !self.is_inclusive_ancestor(id, *n));
        if len != layers.len() {
            self.record(Mutation::TopLayer { node: id })
        }
        self.layers = layers;
    }
}

impl Document {
    pub fn has_detail_toggles(&self) -> bool {
        !self.details_toggles.is_empty()
    }
    /// One record per changed details, in order of its first transition.
    pub fn take_detail_toggles(&mut self) -> Vec<(NodeId, bool)> {
        std::mem::take(&mut self.details_toggles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invoker_references_do_not_keep_detached_targets_or_reuse_a_slot() {
        let mut d = Document::new();
        let source = d.create_element("button", vec![]);
        let target = d.create_element("p", vec![]);
        let kind = InvokerTarget::Command;
        d.append_child(d.root(), source).unwrap();
        d.append_child(d.root(), target).unwrap();
        d.set_attribute(source, kind.attribute(), "");
        d.remember_invoker_target(source, kind, target);
        assert_eq!(d.invoker_target(source, kind, 0), Some(target));
        d.detach(target);
        assert_eq!(d.invoker_target(source, kind, 0), None);
        assert_eq!(d.collect(), 1);
        let replacement = d.create_element("p", vec![]);
        d.append_child(d.root(), replacement).unwrap();
        assert_eq!(d.invoker_target(source, kind, 0), None);
        d.set_attribute(replacement, "id", "t");
        d.set_attribute(source, kind.attribute(), "t");
        assert_eq!(d.invoker_target(source, kind, 1), None);
        assert_eq!(d.invoker_target(source, kind, 3), Some(replacement));
        assert!(d.invoker_targets.is_empty());
        d.set_attribute(source, kind.attribute(), "");
        d.remember_invoker_target(source, kind, replacement);
        d.detach(source);
        assert_eq!(d.collect(), 1);
        assert!(d.invoker_targets.is_empty());
    }
}
