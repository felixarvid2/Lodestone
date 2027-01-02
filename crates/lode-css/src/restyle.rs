//! Incremental restyle (design I6): recompute only the styles that a set of mutations can have
//! changed, and report what kind of rendering work each changed style needs.
//!
//! The result must always equal a full [`crate::compute_styles`]; whatever cannot be decided
//! cheaply and safely makes [`restyle`] return `None`, and the caller restyles everything.
//!
//! # What is recomputed
//!
//! Each [`DirtyRoot`] says what changed at one element. [`restyle`] turns the roots into a plan
//! using what the sheets can depend on (see `selector::Features`):
//!
//! - the element itself is always recomputed;
//! - a changed attribute (or state) whose name appears in a compound that is matched against
//!   ancestors (left of a descendant or child combinator) recomputes the elements below that
//!   the subjects of those selectors can match (see the `invalidation` module);
//! - one that appears left of a sibling combinator, or in `:nth-child(.. of S)`, recomputes
//!   those among and below the siblings;
//! - inserted children are recomputed with everything below them. Of the other children, those
//!   that a selector asks for their place (`:first-child`, `:nth-*`, `+`, `~`) are, if the
//!   change can have moved them, or what such a selector matches below them;
//! - elements that compute their direction from their content (`dir=auto`, `<bdi>`) above a
//!   change, and the ancestors of a
//!   `:hover` / `:active` / `:focus` target whose subtree moved (a structural mutation logs
//!   their [`Mutation::State`] chains, so a `:hover` that newly reaches or no longer reaches a
//!   descendant restyles the subtrees under the chains), are recomputed;
//! - the anchors of `:has()` that a change can reach are recomputed, with what is below or beside
//!   them if the answer changed (see the `has` module).
//!
//! Below a recomputed element that is not recomputed with its subtree, a child is recomputed only
//! if the parent's computed style, inherited-from-parent extra data or custom properties changed
//! (a child can read any property of its parent through `inherit`, so the check is on all of
//! them, not only the inherited ones, except for a few that are animated often, see
//! `cascade::LONERS`); the walk stops at the first element whose influence is
//! unchanged. The walk passes by the ancestors of a recomputed element with the styles they
//! have, to rebuild the matching
//! state (Bloom filter, custom properties, containers). When the sheets have
//! `@starting-style` rules, an element shown from `display: none` is recomputed with its subtree
//! (stopping at `display: none` elements inside it), so that its descendants get the starting
//! styles their transitions start from (see `transition.rs`).
//!
//! The walk follows the flat tree, as inheritance does. A change in one tree only reaches other
//! trees below it there: the host's shadow tree (`:host(..)`), what its slots show
//! (`::slotted()`) and the parts of the hosts in it (`::part()`). A change of the slot
//! assignment is logged as a change of the host's children, which recomputes everything below
//! the host; what is in no slot any more loses its style.
//!
//! `@container` conditions and container query units use the container sizes the styles were
//! computed with ([`StyledDocument::container_sizes`]). The caller lays out and restyles what is
//! below a container that came out with another size ([`restyle_for_container_sizes`]). A changed
//! `container-type`, `container-name` or `font-size` of a container recomputes everything below
//! it, and so do changed custom properties of any element where a `style()` query is.
//!
//! # What falls back to a full restyle (`None`)
//!
//! `@scope` boundaries that more than the element itself tells, or that spent their budget, an
//! element that a `::first-line` rule matches, a `style` attribute that is the first to use
//! container query units, sheets that came or went and do more than match elements (see
//! `sheet_roots`), a change of the root element's `font-size` (every `rem`), a viewport that
//! differs from the one the styles were computed for, more than [`MAX_RESTYLE_ROOTS`] roots, and
//! any walk that spends a match, custom property, generated content or `dir=auto` budget (their
//! results depend on the
//! order of the walk).

use lode_dom::{Document, Mutation, MutationBatch, Namespace, NodeId, States};
use std::rc::Rc;

use crate::cascade::{IncState, LayerKeys, MAX_INDEXED_SELECTORS, Pass, candidates, layer_keys};
use crate::has::Reach;
use crate::invalidation::Targets;
use crate::registered::Registry;
use crate::selector::{Features, SiblingIndex};
use crate::trees::{KeptSets, RuleSets, SheetList};
use crate::var_change::VarChange;
use crate::{
    ChangeKind, ContainerSizes, Environment, PseudoElement, StyledDocument, Stylesheet, Viewport,
    classify,
};

/// Most dirty roots one [`restyle`] call plans for; more makes it return `None`.
pub const MAX_RESTYLE_ROOTS: usize = 4096;
/// Most attribute names recorded for one root before it becomes a whole-subtree root.
const MAX_ATTRS_PER_ROOT: usize = 128;

/// What changed at one element, as recorded in the mutation log.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DirtyRoot {
    pub node: NodeId,
    /// Lower-case names of attributes that changed on the element (`style` included).
    pub attrs: Vec<String>,
    /// The states of the element that changed.
    pub state: States,
    /// The element must be recomputed with everything below it.
    pub subtree: bool,
    /// Children were inserted: these, or some of them were (they may be gone again).
    pub added: Vec<NodeId>,
    /// Children were removed.
    pub removed: bool,
    /// Where elements among them were: the next element after each then, `None` after the last.
    pub gaps: Vec<Option<NodeId>>,
    /// The text inside the element changed (a text node child, not the element's attributes).
    pub text: bool,
    /// The element's own style must be recomputed whatever else is recorded: its animated
    /// values changed (see `transition.rs`). A root that records only a text edit is otherwise
    /// skipped when no selector reads text.
    pub own: bool,
    /// Only the values that its transitions and animations give the element's own style changed,
    /// unless something else is recorded.
    pub animated: bool,
    /// The change can change which form controls are checked or valid (see
    /// [`changes_form_state`]).
    pub form: bool,
}

/// What kind of change a [`DirtyRoot`] describes, for [`DirtyRoot::new`] and the builders.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DirtyKind {
    /// The `style` attribute or another attribute changed; see [`DirtyRoot::attr`].
    Attribute,
    State,
    Subtree,
    Text,
    /// See [`DirtyRoot::own`].
    Own,
    /// See [`DirtyRoot::animated`].
    Animated,
}

impl DirtyRoot {
    /// A root with nothing recorded yet (it still recomputes the element itself).
    pub fn new(node: NodeId) -> DirtyRoot {
        DirtyRoot {
            node,
            attrs: Vec::new(),
            state: States::default(),
            subtree: false,
            added: Vec::new(),
            removed: false,
            gaps: Vec::new(),
            text: false,
            own: false,
            animated: false,
            form: false,
        }
    }

    /// Records that the attribute `name` changed.
    pub fn attr(mut self, name: &str) -> DirtyRoot {
        self.add_attr(name);
        self
    }

    /// [`DirtyRoot::attr`] in place.
    pub fn add_attr(&mut self, name: &str) {
        let name = name.to_ascii_lowercase();
        if self.attrs.len() >= MAX_ATTRS_PER_ROOT {
            self.subtree = true;
        } else if !self.attrs.contains(&name) {
            self.attrs.push(name);
        }
    }

    /// Records a change of `kind`.
    pub fn with(mut self, kind: DirtyKind) -> DirtyRoot {
        match kind {
            DirtyKind::Attribute => {}
            DirtyKind::State => self.state |= States::OTHER,
            DirtyKind::Subtree => self.subtree = true,
            DirtyKind::Text => self.text = true,
            DirtyKind::Own => self.own = true,
            DirtyKind::Animated => self.animated = true,
        }
        self
    }

    /// Records that the children `added` came and `removed` went, and where the elements among
    /// these were (see [`DirtyRoot::gaps`]). Neither: that the children are shown in other places
    /// (the slots of a shadow tree).
    pub fn add_children(&mut self, added: &[NodeId], removed: &[NodeId], gaps: &[Option<NodeId>]) {
        self.subtree |= added.is_empty() && removed.is_empty();
        self.added.extend_from_slice(added);
        self.removed |= !removed.is_empty();
        self.gaps.extend_from_slice(gaps);
    }

    /// Whether children came or went.
    pub(crate) fn children(&self) -> bool {
        self.subtree || self.removed || !self.added.is_empty()
    }

    /// Whether only the text inside changed.
    fn text_only(&self) -> bool {
        self.text
            && self.attrs.is_empty()
            && self.state.is_empty()
            && !self.children()
            && !self.own
            && !self.animated
    }

    /// Whether what it matches and what is declared for it stayed: only animated values changed.
    fn only_animated(&self) -> bool {
        self.animated
            && self.attrs.is_empty()
            && self.state.is_empty()
            && !self.children()
            && !self.own
            && !self.text
            && !self.form
    }

    /// Merges what `other` (same node) records.
    pub fn merge(&mut self, other: &DirtyRoot) {
        for a in &other.attrs {
            if self.attrs.len() >= MAX_ATTRS_PER_ROOT {
                self.subtree = true;
                break;
            }
            if !self.attrs.contains(a) {
                self.attrs.push(a.clone());
            }
        }
        self.state |= other.state;
        self.subtree |= other.subtree;
        self.added.extend_from_slice(&other.added);
        self.removed |= other.removed;
        self.gaps.extend_from_slice(&other.gaps);
        self.text |= other.text;
        self.own |= other.own;
        self.animated |= other.animated;
        self.form |= other.form;
    }
}

/// What [`restyle`] did.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RestyleOutcome {
    /// The elements whose styles changed and how, in tree order. Unchanged elements are not
    /// listed.
    pub changes: Vec<(NodeId, ChangeKind)>,
    /// The styles from before of the elements whose change is [`ChangeKind::Paint`], and of
    /// their `::before` and `::after`, for an embedder that updates its boxes in place.
    pub painted: Vec<(NodeId, Option<PseudoElement>, crate::SharedStyle)>,
    /// The largest kind in `changes` ([`ChangeKind::None`] when nothing changed).
    pub kind: ChangeKind,
    /// How many elements were recomputed.
    pub recomputed: usize,
    /// How many of them got other animated values and nothing else.
    pub animated: usize,
    /// How many had nothing changed that their styles are computed from.
    pub kept: usize,
}

impl RestyleOutcome {
    /// Adds what another restyle after this one did, before anything was painted: the boxes show
    /// the styles from before the first of the two.
    pub fn add(&mut self, next: RestyleOutcome) {
        self.kind = self.kind.max(next.kind);
        self.changes.extend(next.changes);
        self.painted.extend(next.painted);
        self.recomputed += next.recomputed;
        self.animated += next.animated;
        self.kept += next.kept;
    }
}

/// The roots a batch of mutations of `doc` describes, for [`restyle`]: what an embedder without
/// its own dirty tracking passes. `None` when the log overflowed (restyle everything).
/// Mutations of nodes outside the tree are ignored. A change to a `<style>`, `<link>` or `<base>`
/// is not recognised here: the caller must restyle everything for those itself.
pub fn roots_from_mutations(doc: &Document, batch: &MutationBatch) -> Option<Vec<DirtyRoot>> {
    if batch.overflowed {
        return None;
    }
    let mut roots: lode_dom::NodeMap<DirtyRoot> = lode_dom::NodeMap::default();
    let torn = form_controls_torn_out(doc, &batch.records);
    for m in &batch.records {
        let form = changes_form_state(doc, m, torn);
        match m {
            Mutation::Attribute { node, name } if connected(doc, *node) => {
                let root = roots.entry(*node).or_insert_with(|| DirtyRoot::new(*node));
                root.add_attr(name);
                root.form |= form;
            }
            Mutation::State {
                what: States::CARET,
                ..
            } => {}
            Mutation::State { node, what } if connected(doc, *node) => {
                let root = roots.entry(*node).or_insert_with(|| DirtyRoot::new(*node));
                root.state |= *what;
                root.form |= form;
            }
            Mutation::Text { node } if connected(doc, *node) => {
                if let Some(p) = doc.get(*node).and_then(|n| n.parent()) {
                    let root = roots.entry(p).or_insert_with(|| DirtyRoot::new(p));
                    root.text = true;
                    root.form |= form;
                }
            }
            Mutation::Children {
                parent,
                added,
                removed,
                gaps,
            } if connected(doc, *parent) => {
                let root = roots
                    .entry(*parent)
                    .or_insert_with(|| DirtyRoot::new(*parent));
                root.add_children(added, removed, gaps);
                root.form |= form;
            }
            Mutation::Motion { node } if connected(doc, *node) => {
                let root = roots.entry(*node).or_insert_with(|| DirtyRoot::new(*node));
                root.own = true;
            }
            // The SMIL clock moved: animated attributes can change every SVG style.
            Mutation::Smil { .. } => return None,
            Mutation::Attribute { .. }
            | Mutation::State { .. }
            | Mutation::Text { .. }
            | Mutation::Motion { .. }
            | Mutation::Children { .. } => {}
            // `Mutation` is non_exhaustive: an unknown kind is "anything changed".
            _ => return None,
        }
    }
    Some(roots.into_values().collect())
}

/// The attribute name that stands for the checkedness and the validity of a form control in
/// [`Features`] and [`DirtyRoot::attrs`]: no attribute can have it.
pub(crate) const FORM_STATE: &str = " form";

/// Whether the element `n` can match `:checked`, `:default`, `:indeterminate` or a validity
/// pseudo-class, or can change which other elements do.
fn has_form_state(doc: &Document, n: NodeId) -> bool {
    doc.is_associated(n)
        || doc.element(n).is_some_and(|e| {
            matches!(
                e.name.as_str(),
                "input"
                    | "select"
                    | "option"
                    | "optgroup"
                    | "textarea"
                    | "button"
                    | "form"
                    | "fieldset"
                    | "legend"
                    | "output"
                    | "object"
                    | "datalist"
            )
        })
}

/// Whether the mutation can change what `:checked`, `:default`, `:indeterminate` or the validity
/// pseudo-classes match, for its own element or for others: it concerns a form control, or what
/// form controls belong to. For [`DirtyRoot::form`]. `torn`: see [`form_controls_torn_out`].
pub fn changes_form_state(doc: &Document, m: &Mutation, torn: bool) -> bool {
    let of_form = |n: NodeId| has_form_state(doc, n);
    // An `<option>` and a `<textarea>` have their value from the text in them.
    let holds_value = |n: Option<NodeId>| {
        std::iter::successors(n, |&n| doc.get(n)?.parent()).any(|n| {
            doc.element(n).is_some_and(|e| {
                matches!(
                    e.name.as_str(),
                    "option" | "select" | "textarea" | "datalist"
                )
            })
        })
    };
    match m {
        Mutation::Attribute { node, name } => is_form_attribute(name) && of_form(*node),
        // Not of a `<button>` or a `<form>`; see `Features::user_validity`.
        Mutation::State { node, what } => {
            what.intersects(States::OTHER)
                && (doc.is_associated(*node)
                    || doc.element(*node).is_some_and(|e| {
                        matches!(e.name.as_str(), "input" | "select" | "textarea")
                    }))
        }
        Mutation::Text { node } => holds_value(doc.get(*node).and_then(|n| n.parent())),
        Mutation::Children {
            parent,
            added,
            removed,
            ..
        } => {
            holds_value(Some(*parent))
                || added
                    .iter()
                    .chain(removed)
                    .any(|&n| (torn && !connected(doc, n)) || holds_form_control(doc, n))
        }
        _ => true,
    }
}

/// Whether `n` is or has something for [`changes_form_state`], or is gone.
fn holds_form_control(doc: &Document, n: NodeId) -> bool {
    doc.get(n).is_none()
        || has_form_state(doc, n)
        || doc.descendants(n).any(|n| has_form_state(doc, n))
}

/// Whether a form control was taken out of something that is not in the document itself: what
/// went from the document with a control in it then does not show that any more.
pub fn form_controls_torn_out(doc: &Document, records: &[Mutation]) -> bool {
    records.iter().any(|m| match m {
        Mutation::Children {
            parent, removed, ..
        } => {
            !removed.is_empty()
                && !connected(doc, *parent)
                && removed.iter().any(|&n| holds_form_control(doc, n))
        }
        _ => false,
    })
}

/// Whether the checkedness or validity of any form control can depend on the attribute `name` of
/// a control, option or form (`id`: the `form` attribute names it).
fn is_form_attribute(name: &str) -> bool {
    matches!(
        name,
        "checked"
            | "disabled"
            | "form"
            | "id"
            | "max"
            | "maxlength"
            | "min"
            | "minlength"
            | "multiple"
            | "name"
            | "pattern"
            | "readonly"
            | "required"
            | "selected"
            | "size"
            | "step"
            | "type"
            | "value"
    )
}

/// The form states of the controls when the styles were computed.
#[derive(Clone, Debug)]
pub(crate) struct FormStates {
    /// The states that were looked at (see `Features::form`).
    asked: u16,
    of: lode_dom::NodeMap<u16>,
}

impl FormStates {
    /// The elements in the flat tree that can match one of the states `asked`.
    fn now(doc: &Document, asked: u16) -> FormStates {
        let mut of = lode_dom::NodeMap::default();
        let mut stack = vec![doc.flat_children(doc.root())];
        while let Some(top) = stack.last_mut() {
            let Some(n) = top.next() else {
                stack.pop();
                continue;
            };
            if has_form_state(doc, n) {
                of.insert(n, crate::selector::form_states(doc, n, asked));
            }
            stack.push(doc.flat_children(n));
        }
        FormStates { asked, of }
    }

    /// The elements of which a state is not known to be what it was in `before`, as changed by
    /// [`FORM_STATE`].
    fn changed_from(&self, before: Option<&FormStates>) -> Vec<DirtyRoot> {
        let before = before.filter(|b| b.asked == self.asked);
        self.of
            .iter()
            .filter(|&(n, now)| before.and_then(|b| b.of.get(n)) != Some(now))
            .map(|(&n, _)| DirtyRoot::new(n).attr(FORM_STATE))
            .collect()
    }
}

/// The `Features` of every selector of `sheets` (and of their `@scope` preludes).
pub(crate) fn scan_features(sheets: &[&Stylesheet]) -> Features {
    let mut f = Features::default();
    for sheet in sheets {
        for rule in &sheet.rules {
            for sel in &rule.selectors {
                sel.scan_features(&mut f);
            }
            if rule
                .declarations
                .iter()
                .any(crate::custom::declaration_uses_attr)
            {
                f.attr = true;
            }
            f.counts_siblings |= rule
                .declarations
                .iter()
                .any(crate::custom::declaration_uses_sibling);
        }
        f.counts_siblings |= sheet
            .position_tries
            .iter()
            .flat_map(|r| &r.declarations)
            .any(crate::custom::declaration_uses_sibling);
        for scope in &sheet.scopes {
            for sel in scope.start.iter().flatten().chain(&scope.end) {
                sel.scan_boundary(&mut f);
            }
        }
    }
    f
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum Scope {
    SelfOnly,
    Subtree,
}

struct Plan<'d> {
    doc: &'d Document,
    scopes: lode_dom::NodeMap<Scope>,
    /// What to look for below elements (and the document).
    below: lode_dom::NodeMap<Targets>,
}

impl Plan<'_> {
    /// Recomputes what `to` means below `node`.
    fn add_below(&mut self, node: NodeId, to: Targets) {
        if to.is_everything() {
            return self.add(node, Scope::Subtree);
        }
        if to.is_empty() {
            return;
        }
        // The children of a host are somewhere below it, in slots.
        let to = match self.doc.has_shadow_roots() {
            true => to.in_flat_tree(),
            false => to,
        };
        let node = match self.doc.shadow_init(node) {
            Some(_) => self.doc.node(node).parent().unwrap_or(node),
            None => node,
        };
        self.below.entry(node).or_default().add(&to);
    }

    /// Recomputes what `to` means among the siblings of `node` and below them.
    fn add_beside(&mut self, node: NodeId, to: Targets) {
        match self.doc.node(node).parent() {
            Some(p) => self.add_below(p, to.through_parent()),
            None => self.add(node, Scope::Subtree),
        }
    }

    /// Recomputes what the children that came and went at `r` can change.
    fn add_children(&mut self, r: &DirtyRoot, features: &Features) {
        let (doc, node) = (self.doc, r.node);
        if r.added.is_empty() && !r.removed {
            return;
        }
        let in_slots = doc.has_shadow_roots()
            && (doc.shadow_root(node).is_some() || doc.is_element(node, "slot"));
        // The first `<legend>` in it is not disabled with the rest.
        let by_order = doc.is_element(node, "fieldset");
        let counts = |c: NodeId| {
            let style = doc.element(c).and_then(|e| e.attr("style"));
            style.is_some_and(mentions_siblings)
        };
        if in_slots || by_order || features.counts_siblings || doc.children(node).any(counts) {
            return self.add(node, Scope::Subtree);
        }
        let added: lode_dom::NodeSet = r
            .added
            .iter()
            .copied()
            .filter(|&c| doc.get(c).is_some_and(|n| n.parent() == Some(node)))
            .collect();
        for &c in &added {
            self.add(c, Scope::Subtree);
        }
        let (mut own, mut others) = (Vec::new(), Vec::new());
        features.places.changed(
            doc,
            node,
            &added,
            &r.gaps,
            |c| own.push(c),
            |c, to| others.push((c, to.clone())),
        );
        for c in own {
            self.add(c, Scope::SelfOnly);
        }
        for (c, to) in others {
            self.add_below(c, to);
        }
    }

    /// Adds the elements that are looked for.
    fn resolve(&mut self) {
        if self.below.is_empty() {
            return;
        }
        let below = std::mem::take(&mut self.below);
        let (found, everything) = crate::invalidation::find(self.doc, &below, |n| {
            self.scopes.get(&n) == Some(&Scope::Subtree)
        });
        for n in found {
            self.add(n, Scope::SelfOnly);
        }
        for n in everything {
            self.add(n, Scope::Subtree);
        }
    }

    fn add(&mut self, node: NodeId, scope: Scope) {
        // The document node itself is not styled, and neither are the contents of a template:
        // their element children stand in for them. So does the host for a shadow root.
        if self.doc.element(node).is_none() {
            if let Some(host) = self.doc.shadow_init(node).and(self.doc.node(node).parent()) {
                return self.add(host, Scope::Subtree);
            }
            let kids: Vec<NodeId> = self.doc.children(node).collect();
            for c in kids {
                if self.doc.element(c).is_some() {
                    self.add(c, Scope::Subtree);
                }
            }
            return;
        }
        let e = self.scopes.entry(node).or_insert(scope);
        if scope == Scope::Subtree {
            *e = Scope::Subtree;
        }
    }

    fn add_parent_subtree(&mut self, node: NodeId) {
        match self.doc.node(node).parent() {
            Some(p) => self.add(p, Scope::Subtree),
            None => self.add(node, Scope::Subtree),
        }
    }
}

/// Whether the `style` attribute can have a `sibling-index()` or `sibling-count()` in it.
fn mentions_siblings(style: &str) -> bool {
    let b = style.as_bytes();
    // An escape can spell anything.
    b.contains(&b'\\') || b.windows(8).any(|w| w.eq_ignore_ascii_case(b"sibling-"))
}

/// Whether `node` or an ancestor takes its direction from the text below it (`dir=auto`,
/// `<bdi>`).
fn under_auto_direction(doc: &Document, node: NodeId) -> bool {
    let mut cur = Some(node);
    while let Some(a) = cur {
        if doc.element(a).is_some_and(crate::bidi::is_auto) {
            return true;
        }
        cur = doc.get(a).and_then(|n| n.parent());
    }
    false
}

/// Whether `node` is in the document tree.
fn connected(doc: &Document, node: NodeId) -> bool {
    let mut cur = node;
    loop {
        if cur == doc.root() {
            return true;
        }
        match doc.get(cur).and_then(|n| n.parent()) {
            Some(p) => cur = p,
            None => return false,
        }
    }
}

/// Recomputes the styles that `roots` can have changed in `styled`, which must be the result of
/// [`crate::compute_styles`] (or an earlier `restyle`) for the same `sheets` and `viewport` and
/// for the document before the mutations. Afterwards `styled` equals a full restyle of the
/// current document for every element in the tree.
///
/// Returns `None` when an incremental restyle is not possible (see the module documentation).
/// `styled` is then unspecified (partly updated) and must be recomputed with
/// [`crate::compute_styles`].
pub fn restyle(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    styled: &mut StyledDocument,
    roots: &[DirtyRoot],
) -> Option<RestyleOutcome> {
    restyle_with_fonts(doc, sheets, viewport, styled, roots, &crate::NoFontMetrics)
}

/// [`restyle`] resolving `ch` and `ex` with `fonts` (see [`crate::compute_styles_with_fonts`]);
/// it must be the source `styled` was computed with.
pub fn restyle_with_fonts(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    styled: &mut StyledDocument,
    roots: &[DirtyRoot],
    fonts: &dyn crate::FontMetricsSource,
) -> Option<RestyleOutcome> {
    restyle_animated(
        doc,
        sheets,
        viewport,
        styled,
        roots,
        fonts,
        &crate::Overrides::default(),
    )
}

/// [`restyle_with_fonts`] with the animated values of running transitions applied (see
/// `transition.rs`); `styled` must have been computed with the same overrides except at the
/// elements in `roots`.
pub fn restyle_animated(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    styled: &mut StyledDocument,
    roots: &[DirtyRoot],
    fonts: &dyn crate::FontMetricsSource,
    anim: &crate::Overrides,
) -> Option<RestyleOutcome> {
    restyle_animated_with_environment(
        doc,
        sheets,
        viewport,
        styled,
        roots,
        fonts,
        anim,
        &Environment::default(),
    )
}

/// [`restyle_animated`] with the environment variables `env` that `env()` in values and media
/// queries resolved against when `styled` was computed; `styled` must have been computed with
/// the same environment (see [`crate::compute_styles_with_environment`]).
///
/// The sheets may be others than `styled` was computed with: the elements that those which came
/// or went can change are recomputed too, if that can be told.
#[allow(clippy::too_many_arguments)]
pub fn restyle_animated_with_environment(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    styled: &mut StyledDocument,
    roots: &[DirtyRoot],
    fonts: &dyn crate::FontMetricsSource,
    anim: &crate::Overrides,
    env: &Environment,
) -> Option<RestyleOutcome> {
    styled.clear_first_styles();
    let inc = styled.inc()?;
    let new_sheets = inc.sheets.len() != sheets.len()
        || !inc.sheets.iter().zip(sheets).all(|(old, new)| old.is(new));
    if !new_sheets {
        return restyle_from(doc, sheets, viewport, styled, roots, &[], fonts, anim, env);
    }
    if !inc.ok {
        return None;
    }
    // The names that matter to the sheets from before decide what the mutations reach. What
    // only a new sheet asks for is an element it can match, which is recomputed anyway.
    let mut all = roots.to_vec();
    let list = SheetList::new(doc, sheets);
    let registry = Registry::from_sheets(list.document(), inc.vp, &inc.env);
    all.extend(sheet_roots(doc, inc, sheets, &registry, styled)?);
    // The styles of elements with a transition of a registered property keep its value, whatever
    // rules they have.
    let registered = registry.differing(&inc.registry);
    if !registered.is_empty() {
        for node in styled.elements_that_transition(doc, &registered) {
            styled.forget_inputs(node);
            all.push(DirtyRoot::new(node).with(DirtyKind::Own));
        }
    }
    let outcome = restyle_from(doc, sheets, viewport, styled, &all, &[], fonts, anim, env)?;
    let inc = styled.inc_mut()?;
    if !inc.sets.fits(doc, &list) {
        // Nothing was recomputed.
        inc.sets = KeptSets::build(doc, &list, inc.vp, inc.env, Some(&inc.sets));
    }
    let before = std::mem::replace(&mut inc.features, inc.sets.features.clone());
    // They are of the `:has()` of the sheets before.
    inc.has.renumber(&before.has, &inc.features.has);
    inc.sheets = sheets.iter().map(|&s| s.clone()).collect();
    inc.registry = registry;
    Some(outcome)
}

/// Recomputes the styles in `styled` that the content-box `sizes` of the query containers change,
/// which a layout of those styles gave. The rest is as in [`restyle_animated_with_environment`],
/// after which this is for the same update: the transitions of both are decided once, from the
/// styles before the first.
#[allow(clippy::too_many_arguments)]
pub fn restyle_for_container_sizes(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    styled: &mut StyledDocument,
    sizes: ContainerSizes,
    fonts: &dyn crate::FontMetricsSource,
    anim: &crate::Overrides,
    env: &Environment,
) -> Option<RestyleOutcome> {
    let inc = styled.inc_mut()?;
    if !inc.ok || inc.sheets.len() != sheets.len() {
        return None;
    }
    let old = inc.sizes.as_ref()?;
    // What asks for those is not kept apart.
    if old.scroll != sizes.scroll {
        return None;
    }
    let resized: Vec<NodeId> = sizes
        .nodes()
        .chain(old.nodes().filter(|&n| sizes.get(n).is_none()))
        .filter(|&n| old.get(n) != sizes.get(n) && doc.get(n).is_some() && connected(doc, n))
        .collect();
    inc.sizes = Some(std::sync::Arc::new(sizes));
    let outcome = restyle_from(
        doc,
        sheets,
        viewport,
        styled,
        &[],
        &resized,
        fonts,
        anim,
        env,
    )?;
    styled.before_first_change();
    Some(outcome)
}

/// The elements that style sheets which came or went can change, when they only have style
/// rules and `@media`, `@keyframes`, `@font-face` and `@page` rules, or register custom
/// properties (as in `registry`) that nothing else mentions. `None`: everything.
fn sheet_roots(
    doc: &Document,
    inc: &IncState,
    all: &[&Stylesheet],
    registry: &Registry,
    styled: &StyledDocument,
) -> Option<Vec<DirtyRoot>> {
    // Indexes leave out rules above a limit, which these would move.
    let selectors = |s: &Stylesheet| s.rules.iter().map(|r| r.selectors.len()).sum::<usize>();
    if inc.sheets.iter().map(selectors).sum::<usize>() > MAX_INDEXED_SELECTORS
        || all.iter().map(|s| selectors(s)).sum::<usize>() > MAX_INDEXED_SELECTORS
    {
        return None;
    }
    // The first to ask for the sizes of containers needs a layout first. After that the caller
    // compares them with those of the layout (see `StyledDocument::container_sizes`).
    if inc.sizes.is_none() && all.iter().any(|s| s.asks_containers()) {
        return None;
    }
    let mut roots = tree_roots(doc, &inc.sheets, all)?;
    // The sheets of the document.
    let of_document = |s: &&Stylesheet| s.is_of_document();
    let old: Vec<&Stylesheet> = inc.sheets.iter().filter(of_document).collect();
    let new: Vec<&Stylesheet> = all.iter().copied().filter(of_document).collect();
    let (old, new) = (&old[..], &new[..]);
    // Both lists without their common start and end.
    let same = |(a, b): &(&&Stylesheet, &&Stylesheet)| a.is(b);
    let start = old.iter().zip(new).take_while(same).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(same)
        .count();
    let (went, came) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    let stays = |a: &&Stylesheet| came.iter().any(|b| a.is(b));
    let stayed = |b: &&Stylesheet| went.iter().any(|a| a.is(b));
    if start == old.len() && start == new.len() {
        return Some(roots);
    }
    let mut kept = came.iter().copied().filter(stayed);
    if !went
        .iter()
        .copied()
        .filter(stays)
        .all(|a| kept.next().is_some_and(|b| a.is(b)))
        || kept.next().is_some()
    {
        // In another order.
        return None;
    }
    let differ: Vec<&Stylesheet> = went
        .iter()
        .copied()
        .filter(|a| !stays(a))
        .chain(came.iter().copied().filter(|b| !stayed(b)))
        .collect();
    if !differ.iter().all(|s| s.only_adds_rules(false)) {
        return None;
    }
    if !same_layer_order(old, new, inc) {
        return None;
    }
    // What the sheets that differ do with a property is up to their rules.
    let registered = registry.differing(&inc.registry);
    if !registered.is_empty() {
        let kept = all.iter().copied();
        let kept = kept.filter(|a| !differ.iter().any(|d| d.is(a)));
        if crate::var_change::are_mentioned(doc, kept, &registered) {
            return None;
        }
    }
    let mut nodes = candidates(doc, &differ, &SiblingIndex::build(doc), MAX_RESTYLE_ROOTS)?;
    if differ.iter().any(|s| !s.keyframes.is_empty()) {
        nodes.extend(styled.animated_elements(doc));
    }
    roots.extend(
        nodes
            .into_iter()
            .map(|node| DirtyRoot::new(node).with(DirtyKind::Own)),
    );
    Some(roots)
}

/// The hosts of the shadow trees whose sheets are others than before: all below them is
/// restyled. `None`: everything.
fn tree_roots(doc: &Document, old: &[Stylesheet], new: &[&Stylesheet]) -> Option<Vec<DirtyRoot>> {
    if old.iter().all(Stylesheet::is_of_document) && new.iter().all(|s| s.is_of_document()) {
        return Some(Vec::new());
    }
    fn by_tree<'s>(
        sheets: impl Iterator<Item = &'s Stylesheet>,
    ) -> lode_dom::NodeMap<Vec<(u32, &'s Stylesheet)>> {
        let mut trees: lode_dom::NodeMap<Vec<(u32, &Stylesheet)>> = lode_dom::NodeMap::default();
        for sheet in sheets {
            for &(root, place) in &sheet.trees {
                trees.entry(root).or_default().push((place, sheet));
            }
        }
        trees.values_mut().for_each(|t| t.sort_by_key(|s| s.0));
        trees
    }
    let (old, new) = (by_tree(old.iter()), by_tree(new.iter().copied()));
    let none = Vec::new();
    let mut roots = Vec::new();
    for &root in new
        .keys()
        .chain(old.keys().filter(|r| !new.contains_key(r)))
    {
        let (a, b) = (
            old.get(&root).unwrap_or(&none),
            new.get(&root).unwrap_or(&none),
        );
        let same = |(a, b): (&(u32, &Stylesheet), &(u32, &Stylesheet))| {
            a.1.same_content(b.1) && a.1.scope_owner == b.1.scope_owner
        };
        if a.len() == b.len() && a.iter().zip(b).all(same) {
            continue;
        }
        let in_other = |s: &(u32, &Stylesheet), other: &[(u32, &Stylesheet)]| {
            other.iter().any(|o| same((s, o)))
        };
        let mut differ =
            (a.iter().filter(|s| !in_other(s, b))).chain(b.iter().filter(|s| !in_other(s, a)));
        if !differ.all(|s| s.1.only_adds_rules(true)) {
            return None;
        }
        if let Some(host) = doc.get(root).and_then(|r| r.parent())
            && connected(doc, host)
        {
            roots.push(DirtyRoot::new(host).with(DirtyKind::Subtree));
        }
    }
    Some(roots)
}

/// Whether the layers of the document's sheets that stayed are in the same order as before.
fn same_layer_order(old: &[&Stylesheet], new: &[&Stylesheet], inc: &IncState) -> bool {
    let any = |list: &[&Stylesheet]| list.iter().any(|s| !s.layers.is_empty());
    if !any(old) || !any(new) {
        return true;
    }
    let keys = |list: &[&Stylesheet]| {
        let mut keys: LayerKeys = list.iter().map(|s| vec![None; s.layers.len()]).collect();
        let which: Vec<usize> = (0..list.len()).collect();
        layer_keys(list, &which, inc.vp, &inc.env, &mut keys);
        keys
    };
    let (was, is) = (keys(old), keys(new));
    let mut pairs = Vec::new();
    let mut from = 0;
    for (a, was) in old.iter().zip(&was) {
        // Those that stayed are in the same order.
        let Some(at) = new[from..].iter().position(|b| a.is(b)) else {
            continue;
        };
        let is = &is[from + at];
        from += at + 1;
        for (a, b) in was.iter().zip(is) {
            match (a, b) {
                (Some(a), Some(b)) => pairs.push((a.0, b.0)),
                (None, None) => {}
                _ => return false,
            }
        }
    }
    // The same layer can be in several sheets.
    pairs.sort_unstable();
    pairs.dedup();
    pairs.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1)
}

/// [`restyle_animated_with_environment`] for `roots` alone, and for what is below the containers
/// `resized`.
#[allow(clippy::too_many_arguments)]
fn restyle_from(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    styled: &mut StyledDocument,
    roots: &[DirtyRoot],
    resized: &[NodeId],
    fonts: &dyn crate::FontMetricsSource,
    anim: &crate::Overrides,
    env: &Environment,
) -> Option<RestyleOutcome> {
    if roots.len().max(resized.len()) > MAX_RESTYLE_ROOTS {
        return None;
    }
    let vp = crate::cascade::sane_viewport(viewport);
    let env = env.sane();
    // Without the parts that are big and not read here.
    let inc = {
        let inc = styled.inc()?;
        crate::cascade::IncState {
            registry: Default::default(),
            hasher: inc.hasher.clone(),
            rem: inc.rem,
            rlh: inc.rlh,
            vp: inc.vp,
            env: inc.env,
            generated_bytes: inc.generated_bytes,
            scope_tests: inc.scope_tests,
            features: inc.features.clone(),
            sheets: Vec::new(),
            sets: inc.sets.clone(),
            has: Default::default(),
            forms: None,
            sizes: inc.sizes.clone(),
            ok: inc.ok,
        }
    };
    if inc.vp != vp || inc.env != env {
        return None;
    }
    // A text edit that no style reads changes no style, also in a document whose styles this
    // cannot recompute: decided before giving up below, so that the caller does not restyle
    // everything for it (`None` means it must, even for a text edit, as one under `dir=auto`
    // changes that element's direction).
    if !inc.features.text
        && resized.is_empty()
        && roots.iter().all(DirtyRoot::text_only)
        && !roots.iter().any(|r| under_auto_direction(doc, r.node))
    {
        return Some(RestyleOutcome::default());
    }
    if !inc.ok {
        return None;
    }
    // An element that only shows other animated values matches the same selectors as before, and
    // so does every other: what `:has()` and the form states depend on does not matter then.
    let matching = |r: &DirtyRoot| {
        !r.attrs.is_empty()
            || !r.state.is_empty()
            || r.children()
            || r.text
            || !(r.own || r.animated)
    };
    let features = &*inc.features;
    let form = |r: &DirtyRoot| {
        r.form
            || (r.state.intersects(States::OTHER)
                && features.user_validity
                && doc.element(r.node).is_some_and(|e| {
                    matches!(e.name.as_str(), "button" | "object" | "output" | "fieldset")
                }))
    };
    if features.global && roots.iter().any(matching) {
        return None;
    }
    // Which controls are checked or valid can have changed anywhere in the document.
    let mut with_forms = Vec::new();
    let roots = if features.form != 0 && roots.iter().any(form) {
        let now = FormStates::now(doc, features.form);
        let kept = &mut styled.inc_mut()?.forms;
        with_forms.extend_from_slice(roots);
        with_forms.extend(now.changed_from(kept.as_ref()));
        *kept = Some(now);
        &with_forms[..]
    } else {
        roots
    };

    // The text in a `<textarea>` is its value until it gets one.
    let texts = |r: &DirtyRoot| {
        (r.text || r.children()) && doc.element(r.node).is_some_and(|e| e.name == "textarea")
    };
    let mut with_values = Vec::new();
    let roots = if features.text && roots.iter().any(texts) {
        with_values.extend_from_slice(roots);
        for r in with_values.iter_mut().filter(|r| texts(r)) {
            r.add_attr("value");
        }
        &with_values[..]
    } else {
        roots
    };

    // ---- plan ----
    let mut plan = Plan {
        doc,
        scopes: Default::default(),
        below: Default::default(),
    };
    // What came is recomputed with all below it, and what that means for the rest is told from
    // where it came: nothing in it was there before.
    let came: lode_dom::NodeSet = roots
        .iter()
        .flat_map(|r| r.added.iter().map(|&c| (r.node, c)))
        .filter(|&(p, c)| doc.get(c).is_some_and(|n| n.parent() == Some(p)))
        .map(|(_, c)| c)
        .collect();
    let is_new = |node: NodeId| {
        !came.is_empty()
            && std::iter::successors(Some(node), |&n| doc.get(n)?.parent())
                .any(|n| came.contains(&n))
    };
    let mut all_classes = Some(Vec::new());
    for r in roots {
        if doc.get(r.node).is_none() || !connected(doc, r.node) {
            continue;
        }
        let node = r.node;
        if r.only_animated() {
            continue;
        }
        // The document, a shadow root and the contents of a template have no style and no state
        // of their own. (The document is above what has the focus, and is recorded with the rest.)
        let element = doc.element(node).is_some();
        if element && (!r.text_only() || features.text) {
            plan.add(node, Scope::SelfOnly);
        }
        let classes = match r.attrs.iter().any(|a| a == "class") {
            true => styled.changed_classes(doc, node),
            false => Some(Vec::new()),
        };
        let new = is_new(node);
        for a in &r.attrs {
            if features.attr {
                // `attr()` in a declaration reads the element's own attributes.
                plan.add(node, Scope::SelfOnly);
            }
            if new {
                continue;
            }
            plan.add_below(node, features.anc.targets(a, classes.as_deref()));
            plan.add_beside(node, features.sib.targets(a, classes.as_deref()));
            if crate::legacy_html::reaches_cells(a)
                && doc.element(node).is_some_and(|el| el.name == "table")
            {
                // The cells read it.
                plan.add(node, Scope::Subtree);
            }
        }
        match (&mut all_classes, classes) {
            (Some(all), Some(c)) => all.extend(c),
            (all, _) => *all = None,
        }
        if !r.state.is_empty() && element && !new {
            plan.add_below(node, features.anc.state_targets(r.state));
            plan.add_beside(node, features.sib.state_targets(r.state));
        }
        // With an element inside that was there before, it was not empty and is not now.
        let stays_full = || {
            !r.subtree
                && doc
                    .children(node)
                    .any(|c| doc.element(c).is_some() && !came.contains(&c))
        };
        if features.empty_sibling && !new && (r.text || r.children()) && !stays_full() {
            // A change to this element's children can affect following siblings
            // and their descendants, e.g. aside:empty + main p.
            plan.add_parent_subtree(node);
        }
        if r.subtree {
            plan.add(node, Scope::Subtree);
        } else if !new {
            plan.add_children(r, features);
        }
        // Ancestors that take their direction from the text below them.
        let mut cur = Some(node);
        while let Some(a) = cur {
            if doc.element(a).is_some_and(crate::bidi::is_auto) {
                match features.dir {
                    true => plan.add_parent_subtree(a),
                    false => plan.add(a, Scope::SelfOnly),
                }
            }
            cur = doc.get(a).and_then(|n| n.parent());
        }
    }
    let sibling_index = SiblingIndex::build(doc);
    let matched: Vec<&DirtyRoot> = roots
        .iter()
        .filter(|r| matching(r) && doc.get(r.node).is_some() && connected(doc, r.node))
        .collect();
    let answers = &mut styled.inc_mut()?.has;
    crate::has::invalidate(
        doc,
        &features.has,
        &matched,
        all_classes,
        &sibling_index,
        answers,
        |node, reach, to| match reach {
            Reach::Element => plan.add(node, Scope::SelfOnly),
            Reach::Subtree => plan.add_below(node, to.clone()),
            Reach::Siblings => plan.add_beside(node, to.clone()),
        },
    )?;
    plan.resolve();
    for &n in resized {
        // Which of the elements read the size is seen when they are visited.
        plan.add(n, Scope::Subtree);
    }
    // The elements that nothing is recomputed for but their animated values.
    let mut animated = lode_dom::NodeSet::default();
    for r in roots.iter().filter(|r| r.only_animated()) {
        if connected(doc, r.node) && !plan.scopes.contains_key(&r.node) {
            plan.add(r.node, Scope::SelfOnly);
            animated.insert(r.node);
        }
    }
    let scopes = plan.scopes;
    let mut on_path: lode_dom::NodeSet = lode_dom::NodeSet::default();
    for &n in scopes.keys() {
        // The walk follows the flat tree, and never comes to a node that is not in it.
        let mut cur = doc.flat_parent(n);
        while let Some(a) = cur {
            if !on_path.insert(a) {
                break;
            }
            cur = doc.flat_parent(a);
        }
    }

    if doc.has_shadow_roots() {
        // What moved to where no slot shows it is not rendered any more. What moved below
        // something that moved too is in no scope of its own.
        let dirty = scopes
            .iter()
            .filter(|&(_, &scope)| scope == Scope::Subtree)
            .map(|(&n, _)| n);
        for n in dirty.chain(came.iter().copied()) {
            if !doc.is_flat_inclusive_ancestor(doc.root(), n) {
                styled.forget_tree(doc, n);
            }
        }
    }

    if scopes.is_empty() {
        // Nothing can have changed (a text edit that no selector or direction reads).
        return Some(RestyleOutcome::default());
    }

    // ---- walk ----
    let names = styled.inc()?.has.names();
    let list = SheetList::new(doc, sheets);
    let kept = if inc.sets.fits(doc, &list) {
        inc.sets.clone()
    } else {
        KeptSets::build(doc, &list, vp, env, Some(&inc.sets))
    };
    let sets = RuleSets::of(&list, kept.clone());
    let containers = inc.sizes.clone().unwrap_or_default();
    let mut out_changes: Vec<(NodeId, ChangeKind)> = Vec::new();
    let mut painted = Vec::new();
    let mut kind = ChangeKind::None;
    let (mut recomputed, mut reanimated, mut kept_styles) = (0usize, 0usize, 0usize);
    let (rem, rlh, hasher, generated) = (inc.rem, inc.rlh, inc.hasher.clone(), inc.generated_bytes);
    let (final_rem, final_rlh, final_generated, final_scope_tests, ok) = {
        let mut pass = Pass::new(
            doc,
            &list,
            vp,
            fonts,
            &containers,
            styled,
            &sibling_index,
            (rem, rlh, hasher, generated),
            sets,
            env,
        )
        .with_animations(anim)
        .with_scope_tests(inc.scope_tests);
        pass.budget.set_names(names);
        struct Frame<'d> {
            kids: lode_dom::FlatChildren<'d>,
            all: bool,
            influence: bool,
            /// What they inherit differently, when that is all.
            vars: Option<Rc<VarChange>>,
            /// Below an element shown from `display: none` (and no `display: none` since).
            shown: bool,
        }
        let mut stack = vec![Frame {
            kids: doc.flat_children(doc.root()),
            all: false,
            influence: false,
            vars: None,
            shown: false,
        }];
        // The subtree of an element shown from `display: none` is recomputed when starting
        // styles exist: its elements had no before-change style, so they transition from their
        // starting styles (CSS Transitions 2 §3.3), which the cascade computes as it visits them.
        // A `display: none` subtree inside it stays as it is.
        let starting = pass.has_starting();
        let mut changed: Vec<(NodeId, crate::PseudoSet, Option<crate::SharedStyle>)> = Vec::new();
        // Template contents met on the way, walked after the tree that holds them (as the full
        // cascade does): visiting them in place would empty the ancestor path that the elements
        // after the `<template>` need.
        let mut deferred: Vec<Frame> = Vec::new();
        loop {
            let Some(top) = stack.last_mut() else {
                match deferred.pop() {
                    Some(frame) => {
                        stack.push(frame);
                        continue;
                    }
                    None => break,
                }
            };
            let Some(c) = top.kids.next() else {
                stack.pop();
                continue;
            };
            let (all, influence, shown) = (top.all, top.influence, top.shown);
            let vars = top.vars.clone();
            if doc.element(c).is_none() {
                // Elements below a node that is not an element (template contents) are styled
                // as roots, without a parent style: only what is dirty or on the way to it.
                if all || on_path.contains(&c) {
                    deferred.push(Frame {
                        kids: doc.flat_children(c),
                        all,
                        influence: false,
                        vars: None,
                        shown: false,
                    });
                }
                continue;
            }
            let scope = scopes.get(&c).copied();
            let must = all || influence || shown || scope.is_some();
            if !(must || vars.is_some() || on_path.contains(&c)) {
                continue;
            }
            if let Some(change) = vars.as_ref().filter(|_| !must)
                && pass.carry(c, change)
            {
                stack.push(Frame {
                    kids: doc.flat_children(c),
                    all: false,
                    influence: false,
                    vars,
                    shown: false,
                });
                continue;
            }
            // A `style` attribute that starts using container query units needs the layout of
            // the containers first: full restyle.
            if inc.sizes.is_none()
                && doc
                    .element(c)
                    .and_then(|e| e.attr("style"))
                    .is_some_and(crate::mentions_cq_units)
            {
                return None;
            }
            // Only on the way to what changed.
            if !must && vars.is_none() && pass.walk_by(c) {
                stack.push(Frame {
                    kids: doc.flat_children(c),
                    all: false,
                    influence: false,
                    vars: None,
                    shown: false,
                });
                continue;
            }
            let only_animated =
                !(all || influence || shown || vars.is_some()) && animated.contains(&c);
            pass.all_below = all || scope == Some(Scope::Subtree);
            let v = match only_animated.then(|| pass.reanimate(c)).flatten() {
                Some(v) => {
                    reanimated += 1;
                    v
                }
                None => pass.visit(c)?,
            };
            recomputed += 1;
            if v.kept {
                kept_styles += 1;
            } else {
                changed.push((c, v.old_pseudos, v.old));
            }
            let below = all || scope == Some(Scope::Subtree) || v.container;
            if below && doc.has_shadow_roots() {
                pass.forget_unslotted(c);
            }
            stack.push(Frame {
                kids: doc.flat_children(c),
                all: below,
                influence: v.influence,
                vars: v.var_change,
                shown: (shown || (v.shown && starting)) && !v.hidden,
            });
            // Without such an element before, this is the first.
            if pass.rem_changed || pass.rlh_changed || pass.capped() || pass.met_first_line() {
                return None;
            }
        }
        let scope_tests = pass.scope_tests();
        let (_, capped, rem, rlh, generated, _) = pass.finish();
        // Classify after the walk: the pass holds the styled document.
        let ok = !capped;
        let sized = inc.sizes.is_some();
        for (node, old_pseudos, old) in changed {
            if sized {
                styled.note_first_style(node, old.clone(), old_pseudos.clone());
            }
            let pseudos = styled.pseudos(node);
            if !old_pseudos.same_boxes(&pseudos) {
                styled.note_other_style(node);
            }
            let k = classify_visit(
                (doc, styled),
                node,
                old.as_deref(),
                (&old_pseudos, &pseudos),
            );
            if k != ChangeKind::None {
                out_changes.push((node, k));
                kind = kind.max(k);
            }
            if k == ChangeKind::Paint
                && let Some(old) = old
            {
                painted.push((node, None, old));
                for which in [PseudoElement::Before, PseudoElement::After] {
                    if let Some(old) = old_pseudos.get(which)
                        && styled.pseudo(node, which) != Some(&**old)
                    {
                        painted.push((node, Some(which), old.clone()));
                    }
                }
            }
        }
        (rem, rlh, generated, scope_tests, ok)
    };
    if !ok {
        return None;
    }
    styled.tell_changes(doc);
    if let Some(inc) = styled.inc_mut() {
        inc.rem = final_rem;
        inc.rlh = final_rlh;
        inc.sets = kept;
        inc.generated_bytes = final_generated;
        inc.scope_tests = final_scope_tests;
    }
    Some(RestyleOutcome {
        changes: out_changes,
        painted,
        kind,
        recomputed,
        animated: reanimated,
        kept: kept_styles,
    })
}

fn classify_visit(
    (doc, styled): (&Document, &StyledDocument),
    node: NodeId,
    old: Option<&crate::ComputedStyle>,
    (old_pseudos, new_pseudos): (&crate::PseudoSet, &crate::PseudoSet),
) -> ChangeKind {
    let Some(new) = styled.get(node) else {
        return ChangeKind::BoxTree;
    };
    let mut kind = match old {
        // A new element without a box (a `<script>`) adds nothing to the tree.
        None if new.display == crate::Display::None => return ChangeKind::None,
        None => return ChangeKind::BoxTree,
        Some(old) => {
            let shape = doc.element(node).is_some_and(|e| {
                e.namespace == Namespace::Svg && matches!(e.name.as_str(), "rect" | "image")
            });
            match shape {
                true => crate::change::classify_shape(old, new),
                false => classify(old, new),
            }
        }
    };
    if new_pseudos != old_pseudos {
        kind = kind.max(crate::PseudoSet::change_kind(old_pseudos, new_pseudos));
    }
    kind
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Origin, parse_stylesheet};

    fn features(css: &str) -> Features {
        scan_features(&[&parse_stylesheet(css, Origin::Author)])
    }

    #[test]
    fn names_are_recorded_by_position() {
        let f =
            features(".a .b { color: red } [data-x] > span { color: red } #i + p { color: red }");
        assert!(f.anc.classes && f.anc.attr_matters("data-x"));
        assert!(!f.anc.ids && !f.anc.attr_matters("data-y"));
        assert!(f.sib.ids && !f.sib.classes);
        assert!(!f.global);
        // The rightmost compound is the element itself: no widening.
        let f = features(".b { color: red } p.c { color: red }");
        assert_eq!(f, Features::default());
    }

    #[test]
    fn form_states_are_told_apart_and_has_is_not_global() {
        let f =
            features("details:not(:has(> summary)) { color: red } .x:has(+ .a) p { color: red }");
        assert!(!f.global && f.form == 0 && !f.text);
        assert_eq!(f.has.all().len(), 2);
        assert_eq!(f.has.all()[0].reach(), None);
        assert_eq!(f.has.all()[1].reach(), Some(Reach::Subtree));
        assert!(features(".x:has(.a:empty) { color: red }").text);
        assert!(features("form:has(input:checked) { color: red }").form != 0);
        assert!(features("input:checked { color: red }").form != 0);
        assert!(!features("input:invalid { color: red }").user_validity);
        assert!(features("input:user-invalid { color: red }").user_validity);
        let f = features("input:required { color: red }");
        assert!(f.form == 0 && !f.global);
    }

    #[test]
    fn state_and_nth_of_widen_by_position() {
        let f = features("a:hover span { color: red }");
        assert!(f.anc.all && !f.sib.all);
        let f = features(":nth-child(2n of .a) { color: red }");
        assert!(f.sib.classes);
        let f = features(".a:focus + .b { color: red }");
        assert!(f.sib.all);
        // `:disabled` reads ancestors even on the rightmost compound.
        let f = features("input:disabled { color: red }");
        assert!(f.anc.attr_matters("disabled") && !f.anc.attr_matters("class"));
        assert!(features("textarea:placeholder-shown { color: red }").text);
    }

    #[test]
    fn dir_reads_the_nearest_dir_attribute_and_text() {
        let f = features("p:dir(rtl) { color: red }");
        assert!(f.anc.attr_matters("dir") && f.sib.attr_matters("dir"));
        assert!(f.dir && f.text && !f.global);
        let f = features(":has(:dir(rtl)) { color: red }");
        assert!(f.dir && f.text && !f.global);
    }

    #[test]
    fn lang_reads_the_nearest_lang_attribute() {
        // `:lang()` reads the nearest `lang` attribute at or above the element, so a change
        // there can change the element and everything below it, and the following siblings.
        let f = features("p:lang(fr) { color: red }");
        assert!(f.anc.attr_matters("lang") && f.anc.attr_matters("xml:lang"));
        assert!(f.sib.attr_matters("lang"));
        assert!(!f.global && !f.anc.attr_matters("class"));
        let f = features(":lang(en) span { color: red }");
        assert!(f.anc.attr_matters("lang"));
    }
}
