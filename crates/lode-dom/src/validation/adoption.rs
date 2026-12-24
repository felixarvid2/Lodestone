//! Constraint and custom-element state belongs to the node being adopted.
//! Destination controls are fresh and detached until the wrappers move.
use super::{Document, MAX_ENTRY_BYTES, MAX_REGISTRY_NODES, NodeId, entry_bytes};

impl Document {
    /// Preflight the complete subtree before allocating nodes or detaching it.
    pub fn can_adopt_validation(
        &self,
        source: &Document,
        nodes: impl Iterator<Item = NodeId>,
    ) -> bool {
        let from = &source.validation;
        if from.errors.is_empty() && from.states.is_empty() && from.associated.is_empty() {
            return true;
        }
        let to = &self.validation;
        let mut errors = to.errors.len();
        let mut states = to.states.len();
        let mut associated = to.associated.len();
        let mut bytes = 0;
        for old in nodes {
            errors += usize::from(from.errors.contains_key(&old));
            states += usize::from(from.states.contains_key(&old));
            if let Some(entries) = from.associated.get(&old) {
                associated += 1;
                bytes += entry_bytes(entries);
            }
            if errors > MAX_REGISTRY_NODES
                || states > MAX_REGISTRY_NODES
                || associated > MAX_REGISTRY_NODES
                || bytes > MAX_ENTRY_BYTES
            {
                return false;
            }
        }
        bytes == 0
            || to
                .associated
                .values()
                .map(|e| entry_bytes(e))
                .sum::<usize>()
                <= MAX_ENTRY_BYTES - bytes
    }

    /// Move registry entries for a one-to-one mapping to newly allocated
    /// nodes. Recheck the limits here so callers cannot omit the preflight.
    /// The pending validation UI, like focus, belongs to the old view.
    pub fn adopt_validation(
        &mut self,
        source: &mut Document,
        nodes: impl Iterator<Item = (NodeId, NodeId)> + Clone,
    ) -> bool {
        if !self.can_adopt_validation(source, nodes.clone().map(|(id, _)| id)) {
            return false;
        }
        let from = &mut source.validation;
        if from.errors.is_empty()
            && from.states.is_empty()
            && from.associated.is_empty()
            && from.touched.is_empty()
            && from.report.is_none()
        {
            return true;
        }
        let to = &mut self.validation;
        let mut changed = false;
        for (old, new) in nodes {
            if let Some(error) = from.errors.remove(&old) {
                to.errors.insert(new, error);
            }
            if from.touched.remove(&old) {
                to.touched.insert(new);
            }
            if from.report == Some(old) {
                from.report = None;
            }
            if let Some(states) = from.states.remove(&old) {
                to.states.insert(new, states);
            }
            if let Some(entries) = from.associated.remove(&old) {
                to.associated.insert(new, entries);
                changed = true;
            }
        }
        if changed {
            from.association_revision = from.association_revision.wrapping_add(1);
            to.association_revision = to.association_revision.wrapping_add(1);
            to.stale_owners = true;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validation::CUSTOM;

    #[test]
    fn all_registries_have_independent_limits_and_fail_before_moving_any_state() {
        for kind in 0..3 {
            let mut dest = Document::new();
            for _ in 0..MAX_REGISTRY_NODES {
                let id = dest.create_element("x-test", vec![]);
                assert!(match kind {
                    0 => dest.associate_control(id),
                    1 => dest.set_validity(id, CUSTOM, "taken".into()),
                    _ => dest.change_custom_state(id, "ready".into(), true),
                });
            }
            let mut source = Document::new();
            let old = source.create_element("x-test", vec![]);
            assert!(source.associate_control(old));
            assert!(source.set_validity(old, CUSTOM, "move me".into()));
            assert!(source.change_custom_state(old, "chosen".into(), true));
            let revision = source.form_association_revision();
            let new = dest.create_element("x-test", vec![]);
            assert!(!dest.can_adopt_validation(&source, [old].into_iter()));
            assert!(!dest.adopt_validation(&mut source, [(old, new)].into_iter()));
            assert_eq!(source.form_association_revision(), revision);
            assert_eq!(source.validation_message(old), "move me");
            assert!(source.custom_state(old, "chosen"));
            assert!(!dest.custom_state(new, "chosen"));
            assert!(!dest.is_associated(new));
            assert!(!dest.validation.errors.contains_key(&new));
        }
    }

    #[test]
    fn exact_entry_budget_allows_transfer_and_both_association_revisions_advance() {
        let mut source = Document::new();
        let mut dest = Document::new();
        let old = source.create_element("x-score", vec![]);
        let new = dest.create_element("x-score", vec![]);
        let existing = dest.create_element("x-score", vec![]);
        assert!(source.associate_control(old));
        assert!(dest.associate_control(existing));
        assert!(source.set_custom_entries(old, vec![("a".into(), "å".into())]));
        assert!(dest.set_custom_entries(
            existing,
            vec![("b".into(), "b".repeat(MAX_ENTRY_BYTES - 36))]
        ));
        source.mark_interaction(old, true);
        source.report_invalid(old);
        let before = (
            source.form_association_revision(),
            dest.form_association_revision(),
        );
        assert!(dest.adopt_validation(&mut source, [(old, new)].into_iter()));
        assert_ne!(source.form_association_revision(), before.0);
        assert_ne!(dest.form_association_revision(), before.1);
        assert!(dest.validation.touched.contains(&new));
        assert!(!source.validation.touched.contains(&old));
        assert_eq!(source.take_invalid(), None);
        assert_eq!(dest.take_invalid(), None);
        assert_eq!(dest.validation.associated[&new][0].1, "å");
        assert!(!source.is_associated(old));
        assert!(!dest.set_custom_entries(new, vec![("a".into(), "å!".into())]));
    }
}
