//! Which elements a change of inherited custom properties is computed for again.
//!
//! Scripts set custom properties on the root or the body for a few elements (`--vh`,
//! `--scrollbar-width`), and every element inherits them. When that is all that an element's
//! children get differently from it, the restyle only visits the elements below that can read one
//! of the names, and gives the others the new values (see [`crate::cascade::Pass::carry`]). An
//! element can read a name when a rule that mentions it can match the element, going by the
//! subjects of its selectors alone, or when an attribute mentions it. A rule that *sets* the name
//! mentions it too: what is below its element does not inherit the change.
use crate::custom::CustomValue;

use crate::properties::{DeclKind, Declaration};
use crate::selector::{Name, name_of, names_of};
use crate::varmap::{Slot, VarMap};
use crate::{SheetContent, Stylesheet};
use lode_dom::{Document, ElementData, NodeId};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Most custom properties that change at once; more are computed for every element.
const MAX_NAMES: usize = 16;

/// The custom properties that the rules of a sheet mention, each with names of which every
/// element that such a rule can match has one; `None` when some rule asks for no name.
#[derive(Debug, Default)]
pub(crate) struct Mentions(HashMap<Arc<str>, Option<HashSet<Name>>>);

impl Mentions {
    pub(crate) fn of(sheet: &SheetContent) -> Mentions {
        let mut all = Mentions::default();
        let mut names = HashSet::new();
        for rule in &sheet.rules {
            names.clear();
            mentioned(&rule.declarations, &mut names);
            if names.is_empty() {
                continue;
            }
            let mut subjects = Vec::new();
            let named = !rule.starting
                && rule.selectors.iter().all(|s| {
                    s.pseudo_element != Some(crate::PseudoElement::FirstLine)
                        && name_of(s.rightmost(), &mut subjects).is_some()
                });
            for name in names.drain() {
                all.add(name, named.then_some(&subjects[..]));
            }
        }
        // These apply to whatever names them.
        for k in &sheet.keyframes {
            k.frames.iter().for_each(|(_, d)| mentioned(d, &mut names));
        }
        for p in &sheet.position_tries {
            mentioned(&p.declarations, &mut names);
        }
        for name in names {
            all.add(name, None);
        }
        all
    }

    fn add(&mut self, name: Arc<str>, subjects: Option<&[Name]>) {
        let known = self.0.entry(name).or_insert_with(|| Some(HashSet::new()));
        match (known.as_mut(), subjects) {
            (Some(known), Some(subjects)) => known.extend(subjects),
            _ => *known = None,
        }
    }
}

/// Adds the custom properties that `declarations` set or read.
fn mentioned(declarations: &[Declaration], names: &mut HashSet<Arc<str>>) {
    fn one(kind: &DeclKind, names: &mut HashSet<Arc<str>>) {
        match kind {
            DeclKind::Longhand(..) => {}
            DeclKind::Pending(_, p) => p.template.mentions(names),
            DeclKind::Custom(name, value) => {
                names.insert(name.clone());
                if let CustomValue::Template(t) = value {
                    t.mentions(names);
                }
            }
            DeclKind::Logical(flows) => flows.iter().for_each(|k| one(k, names)),
        }
    }
    declarations.iter().for_each(|d| one(&d.kind, names));
}

/// Whether the attributes or the animations of `el` can mention one of `names`.
fn itself_mentions<'n, N: Iterator<Item = &'n str>>(
    doc: &Document,
    el: NodeId,
    data: &ElementData,
    names: impl Fn() -> N,
) -> bool {
    let named = |text: &str| {
        // An escape can spell a name in another way.
        text.contains("--") && names().any(|n| text.contains(n)) || text.contains('\\')
    };
    // `style`, and what `attr()` and presentation attributes read.
    data.attrs.iter().any(|a| named(&a.value)) || !doc.web_animations(el).is_empty()
}

/// Whether the rules of `sheets`, or an element of `doc` by itself, can mention one of the custom
/// properties `names`.
pub(crate) fn are_mentioned<'s>(
    doc: &Document,
    mut sheets: impl Iterator<Item = &'s Stylesheet>,
    names: &[&str],
) -> bool {
    sheets.any(|s| s.has_style_queries() || names.iter().any(|&n| s.mentions().0.contains_key(n)))
        || doc.descendants(doc.root()).any(|el| {
            doc.element(el)
                .is_some_and(|data| itself_mentions(doc, el, data, || names.iter().copied()))
        })
}

/// The custom properties that the elements below another one inherit differently from before,
/// when that is all that changed for them.
pub(crate) struct VarChange {
    /// The hash of the name, the name and the new value.
    names: Vec<(u64, Arc<str>, Slot)>,
    /// Every element that a rule can have used one of them for has one of these.
    readers: HashSet<Name>,
    /// The maps changed so far, by the address of the old one (which is kept, so that no other
    /// gets its address): elements that shared a map share the new one.
    changed: RefCell<HashMap<usize, (VarMap, VarMap)>>,
}

impl VarChange {
    /// `None` when it has to be computed for every element.
    pub(crate) fn new(old: &VarMap, new: &VarMap, sheets: &[&Stylesheet]) -> Option<VarChange> {
        let names = new.changed_from(old, MAX_NAMES)?;
        let mut readers = HashSet::new();
        for sheet in sheets {
            let mentions = sheet.mentions();
            for (_, name, _) in &names {
                if let Some(subjects) = mentions.0.get(name) {
                    readers.extend(subjects.as_ref()?);
                }
            }
        }
        let first = (old.address(), (old.clone(), new.clone()));
        Some(VarChange {
            names,
            readers,
            changed: RefCell::new(HashMap::from([first])),
        })
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(|(_, name, _)| &**name)
    }

    /// Whether the style of `el` can depend on them.
    pub(crate) fn can_reach(&self, doc: &Document, el: NodeId, data: &ElementData) -> bool {
        !self.readers.is_empty() && names_of(data).any(|n| self.readers.contains(&n))
            || itself_mentions(doc, el, data, || self.names())
    }

    /// `old` with the new values.
    pub(crate) fn apply(&self, old: &VarMap) -> VarMap {
        let mut changed = self.changed.borrow_mut();
        let (_, new) = changed.entry(old.address()).or_insert_with(|| {
            let mut new = old.clone();
            for (hash, name, value) in &self.names {
                new.insert(*hash, name.clone(), value.clone(), &mut 0);
            }
            (old.clone(), new)
        });
        new.clone()
    }
}
