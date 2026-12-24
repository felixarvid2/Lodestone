//! The style sheets of `<style>` elements as script sees them (CSSOM).
//!
//! A `<style>` element's sheet is made from its text. Script can then change the sheet's rules
//! without the element's text changing (`insertRule()`, `rule.style`), as libraries do that put
//! all the styles of a page in one empty element. What such a sheet applies is kept here, one
//! text for each rule, so that adding a rule to thousands costs little. The element gets a new
//! sheet, and the rules here go, when its text changes or it leaves the document.
use std::sync::Arc;

use super::{Document, Mutation, NodeId};

/// Most rules of one sheet that script has changed.
pub const MAX_STYLE_RULES: usize = 1 << 15;
/// Longest text of the rules of one such sheet, in bytes.
pub const MAX_STYLE_RULE_BYTES: usize = 2 * 1024 * 1024;
/// Longest text of the rules of all of them in a document, in bytes.
pub const MAX_STYLE_RULE_TOTAL_BYTES: usize = 8 * 1024 * 1024;

/// The sheet of one `<style>` element that script has seen.
#[derive(Clone, Debug)]
pub(crate) struct StyleSheet {
    /// Tells this sheet from the ones the element had before.
    stamp: u64,
    /// The text of each rule, once script has changed one.
    rules: Option<Vec<Arc<str>>>,
    bytes: usize,
}

/// Why a change to the rules of a sheet was not made.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum StyleRulesError {
    /// The element has another sheet now, or none.
    Gone,
    /// There would be too many rules, or too much text.
    TooLarge,
}

impl Document {
    /// The number of the sheet that the connected `<style>` element `id` has now: another one
    /// after its text changed or it was removed and inserted again. Numbers are not reused.
    pub fn style_sheet_stamp(&mut self, id: NodeId) -> Option<u64> {
        if let Some(sheet) = self.style_sheets.get(&id) {
            return Some(sheet.stamp);
        }
        if !self.is_element(id, "style") || !self.is_in_tree(id) {
            return None;
        }
        self.style_sheet_stamps += 1;
        let stamp = self.style_sheet_stamps;
        let sheet = StyleSheet {
            stamp,
            rules: None,
            bytes: 0,
        };
        self.style_sheets.insert(id, sheet);
        Some(stamp)
    }

    /// Puts `rules` in the place of the `removed` rules from `at` on in the sheet `stamp` of the
    /// `<style>` element `id`; with `removed` `None` in the place of all of them. A sheet whose
    /// rules are still those of the element's text takes only the latter.
    pub fn change_style_rules(
        &mut self,
        id: NodeId,
        stamp: u64,
        at: usize,
        removed: Option<usize>,
        rules: Vec<Arc<str>>,
    ) -> Result<(), StyleRulesError> {
        let total: usize = self.style_sheets.values().map(|s| s.bytes).sum();
        let sheet = self.style_sheets.get_mut(&id);
        let sheet = sheet
            .filter(|s| s.stamp == stamp)
            .ok_or(StyleRulesError::Gone)?;
        let mut none = Vec::new();
        let old = match (removed, &mut sheet.rules) {
            (Some(_), None) => return Err(StyleRulesError::Gone),
            (_, Some(rules)) => rules,
            (None, None) => &mut none,
        };
        let range = match removed {
            None => 0..old.len(),
            Some(n) => at..at.saturating_add(n),
        };
        let out = old.get(range.clone()).ok_or(StyleRulesError::Gone)?;
        let size = |rules: &[Arc<str>]| rules.iter().map(|r| r.len() + 1).sum::<usize>();
        let less = size(out);
        let more = size(&rules);
        let count = old.len() - out.len() + rules.len();
        if count > MAX_STYLE_RULES
            || sheet.bytes - less + more > MAX_STYLE_RULE_BYTES
            || total - less + more > MAX_STYLE_RULE_TOTAL_BYTES
        {
            return Err(StyleRulesError::TooLarge);
        }
        old.splice(range, rules);
        sheet.bytes = sheet.bytes - less + more;
        if sheet.rules.is_none() {
            sheet.rules = Some(none);
        }
        self.record(Mutation::Sheets { node: id });
        Ok(())
    }

    /// The text of the sheet of the `<style>` element `id`: what the element has in it, unless
    /// script has changed the rules.
    pub fn style_sheet_text(&self, id: NodeId) -> String {
        match self.style_sheets.get(&id).and_then(|s| s.rules.as_ref()) {
            Some(rules) => rules.join("\n"),
            None => self.text_content(id),
        }
    }

    /// Whether `id` is in the document, or in a shadow tree of it.
    fn is_in_tree(&self, id: NodeId) -> bool {
        self.ancestors(id).any(|p| p == self.root())
    }

    /// The elements with other text and those no longer in the document get new sheets.
    pub(crate) fn forget_style_sheets(&mut self, m: &Mutation) {
        if self.style_sheets.is_empty() {
            return;
        }
        let (at, removed) = match m {
            Mutation::Text { node } => (*node, &[][..]),
            Mutation::Children {
                parent,
                added,
                removed,
                ..
            } if !(added.is_empty() && removed.is_empty()) => (*parent, &removed[..]),
            _ => return,
        };
        let mut next = Some(at);
        while let Some(id) = next {
            self.style_sheets.remove(&id);
            next = self.node(id).parent();
        }
        let holds_one = |id: &NodeId| {
            self.node(*id).first_child().is_some() || self.style_sheets.contains_key(id)
        };
        if removed.iter().any(holds_one) {
            let mut sheets = std::mem::take(&mut self.style_sheets);
            sheets.retain(|&id, _| self.is_in_tree(id));
            self.style_sheets = sheets;
        }
    }
}
