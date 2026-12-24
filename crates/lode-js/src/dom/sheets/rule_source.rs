//! The source of a constructed sheet or an editable link. Keep a newline
//! after every rule internally, including the last one. This matches the
//! page's byte accounting, keeps every range on UTF-8 boundaries and makes
//! an append independent of the number of rules already in the sheet.
use super::MAX_TEXT;
use std::{ops::Range, sync::Arc};

#[derive(Default)]
pub(super) struct RuleSource {
    lengths: Vec<usize>,
    text: String,
}

impl RuleSource {
    pub(super) fn len(&self) -> usize {
        self.lengths.len()
    }

    /// The caller checks the rule indices. Check the aggregate size before
    /// writing any text, including the separators and UTF-8 expansion.
    pub(super) fn replace(&mut self, range: Range<usize>, added: &[Arc<str>]) -> Option<&str> {
        let removed = self.lengths.get(range.clone())?.iter().sum::<usize>();
        let inserted = added
            .iter()
            .try_fold(0usize, |n, s| n.checked_add(s.len() + 1))?;
        let kept = self.text.len() - removed;
        if inserted > MAX_TEXT - kept
            || self.len() - range.len() + added.len() > lode_dom::MAX_STYLE_RULES
        {
            return None;
        }
        let start = if range.end == self.len() {
            kept
        } else {
            self.lengths[..range.start].iter().sum()
        };
        if start == kept {
            self.text.truncate(start);
            for rule in added {
                self.text.push_str(rule);
                self.text.push('\n');
            }
        } else {
            let mut part = String::with_capacity(inserted);
            for rule in added {
                part.push_str(rule);
                part.push('\n');
            }
            self.text.replace_range(start..start + removed, &part);
        }
        self.lengths
            .splice(range, added.iter().map(|s| s.len() + 1));
        Some(self.text.strip_suffix('\n').unwrap_or(""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cssom_splices_preserve_empty_rules_escapes_and_utf8_boundaries() {
        let mut source = RuleSource::default();
        let mut model = Vec::<Arc<str>>::new();
        let mut state = 0x321f_d4cbu32;
        let mut pick = |limit: usize| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 8) as usize % limit
        };
        for _ in 0..1500 {
            let at = pick(model.len() + 1);
            let range = at..at + pick(model.len() - at + 1);
            let samples = [
                "",
                "a{}",
                "\n",
                "☃{--a:ö}",
                "b{content:'🙂'}",
                "@media print {\n  p{}\n}",
            ];
            let rules = (0..pick(5))
                .map(|_| Arc::<str>::from(samples[pick(samples.len())]))
                .collect::<Vec<_>>();
            model.splice(range.clone(), rules.iter().cloned());
            assert_eq!(source.replace(range, &rules).unwrap(), model.join("\n"));
            assert_eq!(source.len(), model.len());
        }
    }

    #[test]
    fn cssom_failed_edit_cannot_corrupt_a_later_replacement() {
        let mut source = RuleSource::default();
        let full = "a".repeat(MAX_TEXT - 1);
        assert_eq!(
            source.replace(0..0, &[Arc::from(full.as_str())]),
            Some(full.as_str())
        );
        assert!(source.replace(0..0, &[Arc::from("")]).is_none());
        assert!(
            source
                .replace(0..1, &[Arc::from("☃".repeat(MAX_TEXT / 3 + 1))])
                .is_none()
        );
        assert_eq!(source.replace(1..1, &[]), Some(full.as_str()));
        assert_eq!(source.replace(0..1, &[Arc::from("p{}")]), Some("p{}"));
        assert_eq!(source.replace(0..1, &[]), Some(""));
    }
}
