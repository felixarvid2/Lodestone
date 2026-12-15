//! Ordered top layer shared by selector matching, layout, focus and hit testing.
use super::{Document, Mutation, NodeId};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Modal,
    Auto,
    Manual,
    Fullscreen,
}
impl Document {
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
