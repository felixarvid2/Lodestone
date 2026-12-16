//! Attribute wrappers are not arena nodes. A handle can outlive removal and
//! still read the last value, even if a new attribute has the same name.
//! Only observed elements need entries. Each position holds a weak token.
//! No observer records, script calls or pins are needed.
use crate::{Document, NodeId};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};

#[derive(Debug, Clone)]
pub struct AttributeHandle(Arc<OnceLock<String>>);

impl AttributeHandle {
    /// None while attached, including for an attached empty attribute.
    pub fn removed_value(&self) -> Option<&str> {
        self.0.get().map(String::as_str)
    }
}

type Slots = Vec<Weak<OnceLock<String>>>;

#[derive(Debug, Default)]
pub(super) struct Handles(HashMap<NodeId, Slots>);

// A cloned arena must not detach attributes in its source.
impl Clone for Handles {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl Handles {
    pub(super) fn remove(&mut self, id: NodeId, index: usize, value: String) {
        let Some(slots) = self.0.get_mut(&id) else {
            return;
        };
        // set_attribute and the parser append new attributes. Removal is
        // the only operation that moves earlier tracked positions.
        if index < slots.len() {
            if let Some(slot) = slots.remove(index).upgrade() {
                let _ = slot.set(value);
            }
            if slots.is_empty() {
                self.0.remove(&id);
            }
        }
    }

    pub(super) fn forget(&mut self, id: NodeId) {
        self.0.remove(&id);
    }
}

impl Document {
    /// Watch an existing attribute by its qualified name. The owner is
    /// responsible for keeping the element live, as for a bare node ID.
    pub fn watch_attribute(&mut self, id: NodeId, name: &str) -> Option<AttributeHandle> {
        let index = self
            .element(id)?
            .attrs
            .iter()
            .position(|a| a.matches(name))?;
        let slots = self.attribute_handles.0.entry(id).or_default();
        if slots.len() <= index {
            slots.resize_with(index + 1, Weak::new);
        }
        let slot = &mut slots[index];
        if let Some(handle) = slot.upgrade() {
            return Some(AttributeHandle(handle));
        }
        let handle = Arc::new(OnceLock::new());
        *slot = Arc::downgrade(&handle);
        Some(AttributeHandle(handle))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Attribute;

    #[test]
    fn only_removal_finishes_an_attribute_and_tracks_index_shifts() {
        let mut d = Document::new();
        let id = d.create_element(
            "p",
            vec![
                Attribute::new("x", "first"),
                Attribute::new("y", "second"),
                Attribute::adjusted(Some("xml"), "lang", "sv"),
            ],
        );
        assert!(d.watch_attribute(id, "z").is_none());
        let y = d.watch_attribute(id, "Y").unwrap();
        let again = d.watch_attribute(id, "y").unwrap();
        let lang = d.watch_attribute(id, "xml:lang").unwrap();
        d.remove_attribute(id, "x");
        d.set_attribute(id, "y", "last");
        let mut copy = d.clone();
        copy.remove_attribute(id, "y");
        assert_eq!(y.removed_value(), None);
        d.remove_attribute(id, "y");
        d.set_attribute(id, "y", "");
        let new = d.watch_attribute(id, "y").unwrap();
        assert_eq!(y.removed_value(), Some("last"));
        assert_eq!(again.removed_value(), Some("last"));
        assert_eq!(new.removed_value(), None);
        assert_eq!(lang.removed_value(), None);
        d.remove_attribute(id, "xml:lang");
        d.remove_attribute(id, "y");
        assert_eq!(lang.removed_value(), Some("sv"));
        assert_eq!(new.removed_value(), Some(""));
        assert!(d.attribute_handles.0.is_empty());
    }

    #[test]
    fn handles_do_not_pin_the_owner_or_follow_a_reused_slot() {
        let mut d = Document::new();
        let id = d.create_element("p", vec![Attribute::new("id", "old")]);
        let old = d.watch_attribute(id, "id").unwrap();
        assert_eq!(d.collect(), 1);
        assert!(d.attribute_handles.0.is_empty());
        let fresh = d.create_element("p", vec![Attribute::new("id", "new")]);
        assert!(d.watch_attribute(id, "id").is_none());
        d.remove_attribute(fresh, "id");
        assert_eq!(old.removed_value(), None);
    }
}
