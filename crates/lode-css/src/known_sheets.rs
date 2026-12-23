//! The author sheets that are in use, by their text.
//!
//! A page collects its sheets again whenever one is added, removed or changed, and pages that
//! make their styles by script do so for every `<style>` they insert. The other sheets are the
//! same as before and need no parsing.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Weak};

use url::Url;

use crate::parser::ImportLayer;
use crate::{MediaCondition, Origin, SheetContent, Stylesheet};

/// What an author sheet is parsed with, besides its text (see
/// [`crate::parse_stylesheet_with_base_and_layer`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetContext {
    pub gates: Vec<MediaCondition>,
    pub base: Option<Url>,
    pub layer: Option<ImportLayer>,
}

/// An author sheet and what it was parsed from. Any thread can parse one, such as the one that
/// fetched the text.
#[derive(Debug)]
pub struct ParsedSheet {
    text: Arc<str>,
    context: SheetContext,
    sheet: Stylesheet,
}

impl ParsedSheet {
    #[must_use]
    pub fn new(text: Arc<str>, context: SheetContext) -> ParsedSheet {
        let SheetContext { gates, base, layer } = &context;
        let sheet = crate::parse_stylesheet_with_base_and_layer(
            &text,
            Origin::Author,
            gates,
            base.as_ref(),
            layer.as_ref(),
        );
        ParsedSheet {
            text,
            context,
            sheet,
        }
    }

    /// The sheet, if it was parsed from this very text in this context.
    #[must_use]
    pub fn get(&self, text: &Arc<str>, context: &SheetContext) -> Option<Stylesheet> {
        (Arc::ptr_eq(&self.text, text) && self.context == *context).then(|| self.sheet.clone())
    }
}

/// Sheets under this many are not swept for ones no longer in use.
const MIN_SWEEP: usize = 64;

/// The sheets this parsed for as long as a [`Stylesheet`] of them exists: it holds no sheet by
/// itself, only their texts.
#[derive(Debug, Default)]
pub struct KnownSheets {
    hasher: RandomState,
    state: RefCell<State>,
}

#[derive(Debug, Default)]
struct State {
    by_hash: HashMap<u64, Vec<Known>>,
    count: usize,
    /// The count at which those no longer in use are removed.
    sweep_at: usize,
}

#[derive(Debug)]
struct Known {
    content: Weak<SheetContent>,
    /// Everything else the parser was given; the origin is the author's.
    source: Box<str>,
    gates: Vec<MediaCondition>,
    base: Option<Url>,
    layer: Option<ImportLayer>,
}

impl KnownSheets {
    /// [`crate::parse_stylesheet_with_base_and_layer`] of an author sheet, or what it gave
    /// before for the same arguments.
    pub fn parse(
        &self,
        source: &str,
        gates: &[MediaCondition],
        base: Option<&Url>,
        layer: Option<&ImportLayer>,
    ) -> Stylesheet {
        let hash = self.hasher.hash_one(source);
        let state = &mut *self.state.borrow_mut();
        let known = state
            .by_hash
            .get(&hash)
            .into_iter()
            .flatten()
            .find_map(|k| {
                (*k.source == *source
                    && k.gates == gates
                    && k.base.as_ref() == base
                    && k.layer.as_ref() == layer)
                    .then(|| k.content.upgrade())?
            });
        if let Some(content) = known {
            return Stylesheet::shared(content);
        }
        let sheet =
            crate::parse_stylesheet_with_base_and_layer(source, Origin::Author, gates, base, layer);
        if state.count >= state.sweep_at.max(MIN_SWEEP) {
            state.by_hash.retain(|_, list| {
                list.retain(|k| k.content.strong_count() > 0);
                !list.is_empty()
            });
            state.count = state.by_hash.values().map(Vec::len).sum();
            state.sweep_at = 2 * state.count;
        }
        state.count += 1;
        state.by_hash.entry(hash).or_default().push(Known {
            content: Arc::downgrade(&sheet.content),
            source: source.into(),
            gates: gates.to_vec(),
            base: base.cloned(),
            layer: layer.cloned(),
        });
        sheet
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(a: &Stylesheet, b: &Stylesheet) -> bool {
        Arc::ptr_eq(&a.content, &b.content)
    }

    #[test]
    fn a_parsed_sheet_is_for_its_text_and_context() {
        let text: Arc<str> = Arc::from("a { color: red }");
        let context = SheetContext {
            gates: vec![MediaCondition::parse("print")],
            base: Some(Url::parse("https://a.example/").unwrap()),
            layer: None,
        };
        let parsed = ParsedSheet::new(text.clone(), context.clone());
        let first = parsed.get(&text, &context).unwrap();
        assert!(same(&first, &parsed.get(&text, &context).unwrap()));
        assert!(parsed.get(&Arc::from(&*text), &context).is_none());
        assert!(parsed.get(&text, &SheetContext::default()).is_none());
        let layer = Some(ImportLayer::Anonymous);
        assert!(
            parsed
                .get(&text, &SheetContext { layer, ..context })
                .is_none()
        );
    }

    #[test]
    fn a_sheet_in_use_is_parsed_once() {
        let known = KnownSheets::default();
        let text = "a { background: url(x.png) }";
        let base = Url::parse("https://a.example/").unwrap();
        let first = known.parse(text, &[], Some(&base), None);
        assert!(same(&first, &known.parse(text, &[], Some(&base), None)));
        // Every argument counts.
        let print = [MediaCondition::parse("print")];
        let layer = ImportLayer::Named(vec!["l".into()]);
        for other in [
            known.parse("a { color: red }", &[], Some(&base), None),
            known.parse(text, &print, Some(&base), None),
            known.parse(text, &[], None, None),
            known.parse(text, &[], Some(&base), Some(&layer)),
        ] {
            assert!(!same(&first, &other));
        }
    }

    #[test]
    fn sheets_out_of_use_are_forgotten() {
        let known = KnownSheets::default();
        for i in 0..10 * MIN_SWEEP {
            known.parse(&format!("a {{ width: {i}px }}"), &[], None, None);
        }
        assert!(known.state.borrow().count <= MIN_SWEEP);
    }
}
