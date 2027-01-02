//! Selector matching, the cascade and computed-value resolution.
//!
//! Custom properties are computed per element before the other properties (they feed
//! `var()`); see `custom.rs` for their model and caps.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::rc::Rc;
use std::sync::Arc;

use crate::WritingMode;
use crate::border_image::{SpecOutset, SpecWidth};
use crate::calc::{Lin, SCalc, SHypot, SNl};
use crate::clip_path::{SpecClipPath, SpecRadius, SpecShape, SpecShapeOutside};
use crate::custom::{
    Budget, CustomValue, PendingCache, RegCtx, compute_element_vars, reset_non_inherited,
    resolve_pending,
};
use crate::env::Environment;
use crate::filter::SpecFilter;
use crate::font_feature_values::FontFeatureValues;
use crate::parser::{MAX_LAYERS, parse_declarations};
use crate::properties::{
    ALL_PROPS, CORNER_PROPS, CORNER_SHAPE_PROPS, DeclKind, DeclValue, Declaration, FontSizeValue,
    FontWeightValue, LineHeightValue, MathDepthValue, PROP_COUNT, Prop, SIDES, Side, SpecBreadth,
    SpecCalcSize, SpecCalcSizeBasis, SpecSize, SpecTemplate, SpecTrack, ThicknessValue, Value,
};
use crate::registered::Registry;
use crate::selector::{
    Combinator, ElementInfo, Feature, MatchBudget, Need, Selector, SiblingIndex, Specificity,
    feature_bit, feature_hash, matches_scoped,
};
use crate::tokenizer::{Token, tokenize};
use crate::transform::SpecFn;
use crate::trees::{OWN_RANK, RuleSets, Seen, SheetList, TreeStack, View, Views};
use crate::values::{ColorValue, Ctx, Length, Lp, Lpa};
use crate::var_change::VarChange;
use crate::varmap::VarMap;
use crate::{
    AlignContent, AlignItems, AutoRepeat, BackgroundAttachment, BackgroundBox,
    BackgroundLayerStyle, BackgroundRepeat, BackgroundRepeatStyle, BackgroundSize,
    BackgroundSizeDim, BlendMode, BorderCollapse, BorderImage, BorderImageOutset, BorderImageSlice,
    BorderImageWidth, BorderStyle, BoxShadow, BoxSizing, Calc, CalcSize, CalcSizeBasis,
    CaptionSide, Clear, Color, ColorScheme, ComputedStyle, CornerRadius, Cursor, Direction,
    Display, Edges, EmptyCells, FieldSizing, FilterFunction, FitTolerance, FlexBasis,
    FlexDirection, FlexWrap, Float, FontKerning, FontOpticalSizing, FontSizeAdjust, FontStyle,
    FontVariantAlternates, FontVariantCaps, FontVariantEastAsian, FontVariantEmoji,
    FontVariantLigatures, FontVariantNumeric, FontVariantPosition, Gap, Gradient, GradientPoint,
    GridAutoFlow, GridLanesDirection, GridLine, GridPlacement, Hyphens, Hypot, ImageOrientation,
    ImageRendering, JustifyContent, LengthPercentage, LengthPercentageAuto, LineBreak, LineHeight,
    Linear, MaskComposite, MaskLayerStyle, MaskMode, Nl, ObjectFit, Origin, Overflow,
    OverflowClipBox, OverflowWrap, OverscrollBehavior, PointerEvents, Position, PositionTryTactic,
    PseudoElement, RubyAlign, RubyPosition, ScrollbarColor, ScrollbarGutter, ScrollbarWidth,
    SelectionStyle, SizeKeyword, StyledDocument, Stylesheet, TabSize, TableLayout, TemplateExtra,
    TextAlign, TextAutospace, TextCombineUpright, TextDecoration, TextDecorationLine,
    TextDecorationSkipInk, TextDecorationStyle, TextDecorationThickness, TextEmphasisPosition,
    TextEmphasisStyle, TextOrientation, TextOverflow, TextShadow, TextSpacingTrim, TextTransform,
    TextTransformExtra, TextUnderlineOffset, TextUnderlinePosition, TextWrapMode, TextWrapStyle,
    TrackBreadth, TrackSize, TransformFunction, TransformOrigin, UnicodeBidi, UserSelect,
    VerticalAlign, Viewport, Visibility, WhiteSpaceCollapse, WhiteSpaceTrim, WordBreak,
    accumulate_decorations,
};
use lode_dom::Document;

const MEDIUM_FONT_SIZE: f32 = 16.0;
const MEDIUM_BORDER_WIDTH: f32 = 3.0;

/// Computed lengths and percentages are clamped to `±MAX_LENGTH` (px or %), font sizes to
/// `0..=MAX_FONT_SIZE` px, border widths and line heights to `0..=MAX_LENGTH` px; NaN becomes
/// 0. No non-finite or huge value leaves this crate.
pub(crate) const MAX_LENGTH: f32 = 1e7;
pub const MAX_FONT_SIZE: f32 = 10_000.0;

fn sane_extent(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, MAX_LENGTH)
    } else {
        0.0
    }
}

fn clamp_to(v: f32, min: f32, max: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(min, max) }
}

/// A computed `<integer>` from a number: NaN becomes 0, the value rounds to the nearest integer
/// with ties toward +infinity (CSS Values 4 §10.12) and clamps to the `i32` range.
fn int_value(n: &crate::values::SpecNumber, ctx: &Ctx) -> Option<i32> {
    let v = n.resolve_f64(ctx)?;
    let v = if v.is_nan() { 0.0 } else { (v + 0.5).floor() };
    Some(v.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32)
}

pub(crate) fn clamp_length(v: f32) -> f32 {
    clamp_to(v, -MAX_LENGTH, MAX_LENGTH)
}

fn clamp_font_size(v: f32) -> f32 {
    clamp_to(v, 0.0, MAX_FONT_SIZE)
}

fn clamp_non_negative(v: f32) -> f32 {
    clamp_to(v, 0.0, MAX_LENGTH)
}

/// At most this many selectors (over all sheets, in sheet order) are indexed for matching;
/// later ones are ignored. Each sheet is already capped at
/// [`MAX_SELECTORS_PER_SHEET`](crate::parser::MAX_SELECTORS_PER_SHEET) with a diagnostic;
/// this bounds the total when a document has many `<style>` elements.
pub(crate) const MAX_INDEXED_SELECTORS: usize = 1 << 17;

/// Ancestor compound tests allowed per style computation: a fixed base plus a per-node
/// allowance, so the bound stays linear in the document size. Ordinary pages need a small
/// fraction of this thanks to the ancestor Bloom filter; see `selector.rs` for what happens
/// when it is spent.
const MATCH_BUDGET_BASE: u64 = 1 << 25;
const MATCH_BUDGET_PER_NODE: u64 = 256;
/// Per-document budget of `:has()` node visits: this base plus `HAS_BUDGET_PER_NODE` per node.
const HAS_BUDGET_BASE: u64 = 1 << 22;
const HAS_BUDGET_PER_NODE: u64 = 32;

/// Location of one selector of one rule.
#[derive(Copy, Clone)]
pub(crate) struct Entry {
    sheet: u32,
    rule: u32,
    sel: u32,
}

/// A selector in a bucket, with what an element needs for it to match.
#[derive(Copy, Clone)]
pub(crate) struct Candidate {
    need: Need,
    entry: Entry,
}

/// Rules bucketed by the id / class / type of their rightmost compound.
/// Every selector is in exactly one bucket.
/// The rules of one tree: the document's, or those of the shadow trees with one list of sheets.
/// [`RuleSets`] has them all.
pub(crate) struct RuleIndex<'a> {
    sheets: &'a [&'a Stylesheet],
    core: Arc<IndexCore>,
}

impl std::ops::Deref for RuleIndex<'_> {
    type Target = IndexCore;
    fn deref(&self) -> &IndexCore {
        &self.core
    }
}

/// What a [`RuleIndex`] finds rules by. It names them by their place in the sheets, so it can be
/// kept for the next computation with the same sheets (see [`crate::trees::KeptSets`]).
pub(crate) struct IndexCore {
    /// Selectors without a pseudo-element, and those ending in `::before` / `::after` / `::marker`.
    normal: Buckets,
    before: Buckets,
    after: Buckets,
    marker: Buckets,
    details_content: Buckets,
    file_selector_button: Buckets,
    first_letter: Buckets,
    first_line: Buckets,
    selection: Buckets,
    target_text: Buckets,
    placeholder: Buckets,
    /// By the numbers of [`RuleSets::highlights`].
    highlights: Vec<Buckets>,
    backdrop: Buckets,
    /// Selectors that end in `::slotted()` and `::part()` (then `::before` and so on).
    slotted: Buckets,
    parts: Buckets,
    /// The selectors of `@starting-style` rules (CSS Transitions 2 §3.3), without a
    /// pseudo-element and ending in `::before` / `::after` / `::marker`: they only take part in
    /// starting styles (see [`RuleIndex::matching_starting_rules`]); the others are not indexed.
    starting: [Buckets; 4],
    /// Active keyframes by name, resolved by origin, layer and source order.
    keyframes: KeyframeIndex,
    /// The active `@position-try` rules by name (the last one wins).
    position_tries: HashMap<Arc<str>, (usize, usize)>,
    /// Whether any `@starting-style` selector is indexed (most documents have none).
    pub(crate) has_starting: bool,
    /// Whether any `::first-line` rule is indexed (most documents have none).
    pub(crate) has_first_line: bool,
    /// Whether any author or user `::marker` rule is indexed.
    pub(crate) has_marker: bool,
}

/// A style rule that matches an element: `(sheet, rule, specificity, scope proximity, rank)`.
/// The rank orders the trees the rules come from (see [`crate::trees::OWN_RANK`]). The proximity
/// is the number of generations or sibling-element hops to the scoping root, [`NO_SCOPE`] for a
/// rule outside `@scope` (infinite proximity).
pub(crate) type Hit = (usize, usize, Specificity, u32, u8);
pub(crate) const NO_SCOPE: u32 = u32::MAX;

/// The rank of a name's keyframes, and their `(sheet, rule)`.
type KeyframeIndex = HashMap<Arc<str>, ((u8, u32), (usize, usize))>;

/// Cascade-layer sort keys: `(normal, important)`. Normal declarations: a larger key wins and
/// unlayered styles are above every layer. Important ones: the order reverses (a larger key
/// still wins), so unlayered is the lowest.
type LayerKey = (u32, u32);
pub(crate) type LayerKeys = Vec<Vec<Option<LayerKey>>>;
/// Key of unlayered declarations.
const UNLAYERED: LayerKey = (u32::MAX, 0);

/// Merges the layer trees of all sheets in `list` (one tree's) of each origin (Cascade 5 §6.4): layers are ordered by
/// first appearance, and a layer sorts after its own sublayers. Occurrences inside `@media`
/// blocks that do not apply establish nothing. Keys are only comparable within one origin.
pub(crate) fn layer_keys(
    sheets: &[&Stylesheet],
    list: &[usize],
    viewport: Viewport,
    env: &Environment,
    out: &mut LayerKeys,
) {
    for origin in [Origin::UserAgent, Origin::Author] {
        // Global layers: parent and children in order of creation.
        let mut parents: Vec<Option<usize>> = Vec::new();
        let mut named: HashMap<(Option<usize>, Arc<str>), usize> = HashMap::new();
        let mut maps: Vec<(usize, Vec<Option<usize>>)> = Vec::new();
        for &si in list {
            let sheet = sheets[si];
            if sheet.origin != origin || sheet.layer_events.is_empty() {
                continue;
            }
            let active = sheet.active_media_with_env(viewport, env);
            let mut map: Vec<Option<usize>> = vec![None; sheet.layers.len()];
            for ev in &sheet.layer_events {
                if ev
                    .media
                    .is_some_and(|m| !active.get(m).copied().unwrap_or(false))
                {
                    continue;
                }
                // Missing ancestors first (parents precede children in the sheet's list).
                let mut chain = vec![ev.layer];
                while let Some(p) = sheet.layers[*chain.last().unwrap_or(&0)].parent
                    && map[p].is_none()
                {
                    chain.push(p);
                }
                for &l in chain.iter().rev() {
                    if map[l].is_some() {
                        continue;
                    }
                    let node = &sheet.layers[l];
                    let gparent = match node.parent {
                        Some(p) => match map[p] {
                            Some(g) => Some(g),
                            None => break,
                        },
                        None => None,
                    };
                    let existing = node
                        .name
                        .as_ref()
                        .and_then(|n| named.get(&(gparent, n.clone())).copied());
                    map[l] = match existing {
                        Some(g) => Some(g),
                        None if parents.len() >= MAX_LAYERS => None,
                        None => {
                            parents.push(gparent);
                            let g = parents.len() - 1;
                            if let Some(n) = &node.name {
                                named.insert((gparent, n.clone()), g);
                            }
                            Some(g)
                        }
                    };
                }
            }
            maps.push((si, map));
        }
        // Post-order ranks: children (in creation order) before their parent.
        let n = parents.len();
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut roots: Vec<usize> = Vec::new();
        for (g, p) in parents.iter().enumerate() {
            match p {
                Some(p) => children[*p].push(g),
                None => roots.push(g),
            }
        }
        let mut rank = vec![0u32; n];
        let mut next = 0u32;
        let mut stack: Vec<(usize, usize)> = Vec::new();
        let mut visit = |root: usize, stack: &mut Vec<(usize, usize)>| {
            stack.push((root, 0));
            while let Some(&mut (g, ref mut k)) = stack.last_mut() {
                if let Some(&c) = children[g].get(*k) {
                    *k += 1;
                    stack.push((c, 0));
                } else {
                    rank[g] = next;
                    next += 1;
                    stack.pop();
                }
            }
        };
        for r in roots {
            visit(r, &mut stack);
        }
        for (si, map) in maps {
            for (l, g) in map.into_iter().enumerate() {
                out[si][l] = g.map(|g| (rank[g], n as u32 - rank[g]));
            }
        }
    }
}

#[derive(Default)]
struct Buckets {
    by_id: ByName,
    by_class: ByName,
    by_tag: ByName,
    universal: Vec<Candidate>,
    /// [`feature_bit`]s of the names the maps have: a name with no bit needs no lookup.
    names: u128,
}

/// The selectors whose rightmost compound has a name.
type ByName = HashMap<Box<str>, Vec<Candidate>>;

impl Buckets {
    #[inline]
    fn is_empty(&self) -> bool {
        self.by_id.is_empty()
            && self.by_class.is_empty()
            && self.by_tag.is_empty()
            && self.universal.is_empty()
    }
    /// The class with the fewest selectors so far. Style sheets with a common class in every
    /// selector (`.dir.x1`, `.dir.x2` and so on) would have them all in one list by the first.
    fn rarest<'c>(&self, classes: &'c [String]) -> Option<&'c str> {
        match classes {
            [] => None,
            [only] => Some(only),
            _ => classes
                .iter()
                .min_by_key(|c| self.by_class.get(c.as_str()).map_or(0, Vec::len))
                .map(String::as_str),
        }
    }

    fn insert(&mut self, sel: &Selector, entry: Entry) {
        let c = sel.rightmost();
        let e = Candidate {
            need: Need::of(sel),
            entry,
        };
        let (map, kind, name) = if let Some(id) = c.ids.first() {
            (&mut self.by_id, Feature::Id, id.as_str())
        } else if let Some(cl) = self.rarest(&c.classes) {
            (&mut self.by_class, Feature::Class, cl)
        } else if let Some(t) = &c.tag {
            // Tags are bucketed in lower case; inert XML names match case-sensitively in
            // `matches_compound`, so a shared bucket is only a false positive there.
            let lower = t.to_ascii_lowercase();
            self.names |= feature_bit(feature_hash(Feature::Tag, &lower));
            match self.by_tag.get_mut(lower.as_str()) {
                Some(list) => list.push(e),
                None => {
                    self.by_tag.insert(lower.into_boxed_str(), vec![e]);
                }
            }
            return;
        } else {
            self.universal.push(e);
            return;
        };
        self.names |= feature_bit(feature_hash(kind, name));
        match map.get_mut(name) {
            Some(list) => list.push(e),
            None => {
                map.insert(name.into(), vec![e]);
            }
        }
    }
}

impl IndexCore {
    pub(crate) fn has_selection(&self) -> bool {
        !self.selection.is_empty()
    }

    pub(crate) fn has_target_text(&self) -> bool {
        !self.target_text.is_empty()
    }
}

impl<'a> RuleIndex<'a> {
    /// Indexes the rules of the sheets in `list` whose enclosing `@media` queries all match
    /// `viewport`. `highlights` names the custom highlights and `indexed` counts the selectors
    /// of all indexes.
    pub(crate) fn build(
        sheets: &'a [&'a Stylesheet],
        list: &[usize],
        viewport: Viewport,
        env: &Environment,
        layer_keys: &LayerKeys,
        highlights: &mut Vec<Arc<str>>,
        indexed: &mut usize,
    ) -> Arc<IndexCore> {
        let mut ix = IndexCore {
            normal: Buckets::default(),
            before: Buckets::default(),
            after: Buckets::default(),
            marker: Buckets::default(),
            details_content: Buckets::default(),
            file_selector_button: Buckets::default(),
            first_letter: Buckets::default(),
            first_line: Buckets::default(),
            selection: Buckets::default(),
            target_text: Buckets::default(),
            placeholder: Buckets::default(),
            highlights: vec![],
            backdrop: Buckets::default(),
            slotted: Buckets::default(),
            parts: Buckets::default(),
            starting: Default::default(),
            keyframes: HashMap::new(),
            position_tries: HashMap::new(),
            has_starting: false,
            has_first_line: false,
            has_marker: false,
        };
        for &si in list {
            let sheet = sheets[si];
            let active = sheet.active_media_with_env(viewport, env);
            for (ri, rule) in sheet.rules.iter().enumerate() {
                if rule
                    .media
                    .is_some_and(|m| !active.get(m).copied().unwrap_or(false))
                {
                    continue;
                }
                if rule
                    .layer
                    .is_some_and(|l| layer_keys[si].get(l).copied().flatten().is_none())
                {
                    continue;
                }
                for (k, sel) in rule.selectors.iter().enumerate() {
                    if *indexed >= MAX_INDEXED_SELECTORS {
                        return Arc::new(ix);
                    }
                    *indexed += 1;
                    let e = Entry {
                        sheet: si as u32,
                        rule: ri as u32,
                        sel: k as u32,
                    };
                    if let Some(c) = sel.crosses() {
                        // Starting styles of slotted elements and parts are not supported.
                        if !rule.starting {
                            let across = match c {
                                Combinator::Part => &mut ix.parts,
                                _ => &mut ix.slotted,
                            };
                            across.insert(sel, e);
                        }
                        continue;
                    }
                    if rule.starting {
                        let Some(slot) = starting_slot(sel.pseudo_element) else {
                            continue;
                        };
                        ix.has_starting = true;
                        ix.starting[slot].insert(sel, e);
                        continue;
                    }
                    let buckets = match sel.pseudo_element {
                        None => &mut ix.normal,
                        Some(PseudoElement::Before) => &mut ix.before,
                        Some(PseudoElement::After) => &mut ix.after,
                        Some(PseudoElement::Marker) => {
                            if sheet.origin != Origin::UserAgent {
                                ix.has_marker = true;
                            }
                            &mut ix.marker
                        }
                        Some(PseudoElement::DetailsContent) => &mut ix.details_content,
                        Some(PseudoElement::FileSelectorButton) => &mut ix.file_selector_button,
                        Some(PseudoElement::FirstLetter) => &mut ix.first_letter,
                        Some(PseudoElement::Selection) => &mut ix.selection,
                        Some(PseudoElement::TargetText) => &mut ix.target_text,
                        Some(PseudoElement::Placeholder) => &mut ix.placeholder,
                        Some(PseudoElement::Highlight(_)) => {
                            let Some(name) = &sel.highlight_name else {
                                continue;
                            };
                            let i = match highlights.iter().position(|key| key == name) {
                                Some(i) => i,
                                None if highlights.len() >= 32 => continue,
                                None => {
                                    highlights.push(name.clone());
                                    highlights.len() - 1
                                }
                            };
                            if ix.highlights.len() <= i {
                                ix.highlights.resize_with(i + 1, Buckets::default);
                            }
                            &mut ix.highlights[i]
                        }
                        Some(PseudoElement::Backdrop) => &mut ix.backdrop,
                        Some(PseudoElement::FirstLine) => {
                            ix.has_first_line = true;
                            &mut ix.first_line
                        }
                    };
                    buckets.insert(sel, e);
                }
            }
            for (ki, rule) in sheet.keyframes.iter().enumerate() {
                if rule
                    .media
                    .is_some_and(|m| !active.get(m).copied().unwrap_or(false))
                {
                    continue;
                }
                let rank = (
                    importance_level(sheet.origin, false),
                    rule.layer
                        .and_then(|l| layer_keys[si].get(l).copied().flatten())
                        .unwrap_or(UNLAYERED)
                        .0,
                );
                if ix
                    .keyframes
                    .get(&rule.name)
                    .is_none_or(|(old, _)| *old <= rank)
                {
                    ix.keyframes.insert(rule.name.clone(), (rank, (si, ki)));
                }
            }
            for (ri, rule) in sheet.position_tries.iter().enumerate() {
                if rule
                    .media
                    .is_some_and(|m| !active.get(m).copied().unwrap_or(false))
                {
                    continue;
                }
                ix.position_tries.insert(rule.name.clone(), (si, ri));
            }
        }
        Arc::new(ix)
    }

    /// The index `core` made of `sheets`.
    pub(crate) fn of(sheets: &'a [&'a Stylesheet], core: Arc<IndexCore>) -> Self {
        RuleIndex { sheets, core }
    }

    pub(crate) fn position_try(&self, name: &str) -> Option<&'a [Declaration]> {
        let &(si, ri) = self.position_tries.get(name)?;
        Some(&self.sheets[si].position_tries[ri].declarations)
    }

    pub(crate) fn keyframes(&self, name: &str) -> Option<&'a crate::animation::Keyframes> {
        let &(_, (si, ki)) = self.keyframes.get(name)?;
        Some(&self.sheets[si].keyframes[ki])
    }

    /// Adds the rules of this tree that match `el` (or its `pseudo` generated box) to `hits`,
    /// one entry per matching selector, in no particular order. `starting`: the
    /// `@starting-style` rules only (an element, or its `::before` / `::after` / `::marker` box).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn matching(
        &self,
        el: &ElementInfo<'_>,
        view: &View<'_, '_>,
        budget: &mut MatchBudget,
        pseudo: Option<PseudoElement>,
        starting: bool,
        hits: &mut Vec<Hit>,
    ) {
        let across = matches!(view.seen, Seen::Slotted | Seen::Part(_));
        let b = match pseudo {
            _ if across && starting => return,
            _ if matches!(view.seen, Seen::Slotted) => &self.slotted,
            _ if across => &self.parts,
            _ if starting => match starting_slot(pseudo) {
                Some(slot) => &self.starting[slot],
                None => return,
            },
            None => &self.normal,
            Some(PseudoElement::Before) => &self.before,
            Some(PseudoElement::After) => &self.after,
            Some(PseudoElement::Marker) => &self.marker,
            Some(PseudoElement::DetailsContent) => &self.details_content,
            Some(PseudoElement::FileSelectorButton) => &self.file_selector_button,
            Some(PseudoElement::FirstLetter) => &self.first_letter,
            Some(PseudoElement::FirstLine) => &self.first_line,
            Some(PseudoElement::Selection) => &self.selection,
            Some(PseudoElement::TargetText) => &self.target_text,
            Some(PseudoElement::Placeholder) => &self.placeholder,
            Some(PseudoElement::Highlight(i)) => match self.highlights.get(i as usize) {
                Some(b) => b,
                None => return,
            },
            Some(PseudoElement::Backdrop) => &self.backdrop,
        };
        if b.is_empty() {
            return;
        }
        let View { path, filter, .. } = *view;
        let depth = path.len().saturating_sub(1);
        // A host seen from inside its tree and an element of another tree are matched in their
        // own ways (see `matches_host`, `matches_across`), which `Need` says nothing about.
        let quick = !across && !matches!(view.seen, Seen::Host);
        let mut test = |list: &[Candidate]| {
            for c in list {
                if quick && !c.need.may_match(el, filter) {
                    continue;
                }
                let Entry { sheet, rule, sel } = c.entry;
                let (si, ri) = (sheet as usize, rule as usize);
                let rule = &self.sheets[si].rules[ri];
                let sel = &rule.selectors[sel as usize];
                if across {
                    let named = match &view.seen {
                        Seen::Part(names) => sel.part.iter().all(|n| names.contains(&n.as_str())),
                        _ => true,
                    };
                    if !named || sel.pseudo_element != pseudo {
                        continue;
                    }
                }
                let mut holds = |scope: Option<lode_dom::NodeId>| {
                    if across {
                        crate::selector::matches_across(sel, el, path, filter, budget, scope)
                    } else {
                        matches_scoped(sel, path, filter, budget, scope)
                    }
                };
                match rule.scope {
                    None => {
                        if holds(None) {
                            hits.push((si, ri, sel.specificity, NO_SCOPE, view.rank));
                        }
                    }
                    // A scoped rule: tried against each scoping root the element is in scope
                    // of; the nearest root that matches gives the (smallest) proximity.
                    Some(local) => {
                        let Some(g) = view.scopes.global(si, local) else {
                            continue;
                        };
                        let mut nearest: Option<u32> = None;
                        for r in view.scopes.roots(g, depth) {
                            if nearest == Some(0) {
                                break;
                            }
                            if holds(Some(r.node)) {
                                let near = r.proximity(depth as u32);
                                if nearest.is_none_or(|n| near < n) {
                                    nearest = Some(near);
                                }
                            }
                        }
                        if let Some(near) = nearest {
                            hits.push((si, ri, sel.specificity, near, view.rank));
                        }
                    }
                }
            }
        };
        // Candidates are unique: each selector sits in one bucket, and each bucket is
        // visited at most once (the class set has no duplicates).
        test(&b.universal);
        // A host seen from inside its tree has no name, id or class.
        if !matches!(view.seen, Seen::Host) {
            let data = el.data();
            let named = |h: u32| b.names & feature_bit(h) != 0;
            // In the order of `ElementInfo::hashes`: the tag, the id, the classes.
            let mut hashes = el.hashes.iter().copied();
            let tag_named = hashes.next().is_none_or(named);
            if let Some(id) = el.id()
                && hashes.next().is_none_or(named)
                && let Some(v) = b.by_id.get(id)
            {
                test(v);
            }
            for c in el.classes() {
                if hashes.next().is_none_or(named)
                    && let Some(v) = b.by_class.get(&**c)
                {
                    test(v);
                }
            }
            // Tags are bucketed in lower case; most names already are.
            let local = crate::selector::element_local_name(data);
            let lower;
            let tag = if local.bytes().any(|c| c.is_ascii_uppercase()) {
                lower = local.to_ascii_lowercase();
                lower.as_str()
            } else {
                local
            };
            if tag_named && let Some(v) = b.by_tag.get(tag) {
                test(v);
            }
        }
    }
}

/// The elements of `doc`, which has no shadow roots, that a rule of `sheets` may match (or a
/// generated box of theirs): a few too many, none too few. `None` when there are more than
/// `most`.
pub(crate) fn candidates(
    doc: &Document,
    sheets: &[&Stylesheet],
    siblings: &SiblingIndex,
    most: usize,
) -> Option<Vec<lode_dom::NodeId>> {
    let mut b = Buckets::default();
    let entry = Entry {
        sheet: 0,
        rule: 0,
        sel: 0,
    };
    for sel in sheets
        .iter()
        .flat_map(|s| &s.rules)
        .flat_map(|r| &r.selectors)
    {
        b.insert(sel, entry);
    }
    let mut found = Vec::new();
    if b.is_empty() {
        return Some(found);
    }
    let mut filter = crate::selector::AncestorFilter::default();
    // The children to visit, and the hashes of the element they are in.
    let mut stack = vec![(doc.children(doc.root()), Vec::new())];
    let mut templates = Vec::new();
    loop {
        let Some((children, _)) = stack.last_mut() else {
            match templates.pop() {
                Some(n) => stack.push((doc.children(n), Vec::new())),
                None => break,
            }
            continue;
        };
        let Some(n) = children.next() else {
            if let Some((_, hashes)) = stack.pop() {
                filter.remove_all(&hashes);
            }
            continue;
        };
        let Some(data) = doc.element(n) else {
            // Styled without the ancestors around it (see `compute_styles_with`).
            if matches!(doc.data(n), lode_dom::NodeData::TemplateContents) {
                templates.push(n);
            }
            continue;
        };
        let el = ElementInfo::new(doc, n, data, siblings, None);
        let any = |list: Option<&Vec<Candidate>>| {
            list.is_some_and(|l| l.iter().any(|c| c.need.may_match(&el, &filter)))
        };
        if any(Some(&b.universal))
            || el.id().is_some_and(|id| any(b.by_id.get(id)))
            || el.classes().iter().any(|&c| any(b.by_class.get(c)))
            || any(b.by_tag.get(
                crate::selector::element_local_name(data)
                    .to_ascii_lowercase()
                    .as_str(),
            ))
        {
            if found.len() == most {
                return None;
            }
            found.push(n);
        }
        filter.insert_all(&el.hashes);
        stack.push((doc.children(n), el.hashes));
    }
    Some(found)
}

/// Puts what [`RuleIndex::matching`] found in source order, one entry per rule and tree: its
/// most specific matching selector (the nearest root among equally specific ones, which sort
/// first).
pub(crate) fn order_hits(hits: &mut Vec<Hit>) {
    if hits.len() < 2 {
        return;
    }
    hits.sort_unstable_by_key(|h| (h.0, h.1, h.4, h.2, h.3));
    hits.dedup_by(|h, kept| {
        let same_rule = kept.0 == h.0 && kept.1 == h.1 && kept.4 == h.4;
        if same_rule && h.2 > kept.2 {
            *kept = *h;
        }
        same_rule
    });
}

/// The `@starting-style` buckets of [`RuleIndex`] that hold selectors for `pseudo`: the
/// element and the generated boxes that transition.
fn starting_slot(pseudo: Option<PseudoElement>) -> Option<usize> {
    match pseudo {
        None => Some(0),
        Some(PseudoElement::Before) => Some(1),
        Some(PseudoElement::After) => Some(2),
        Some(PseudoElement::Marker) => Some(3),
        _ => None,
    }
}

/// Per-element data that the contract's `ComputedStyle` cannot carry but inheritance needs.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Extra {
    /// The relative colour (origin `currentcolor`) that background-color (0) and the border
    /// colours (1..=4, by side) were declared with, inherited unresolved.
    relative: [Option<Arc<Vec<Token>>>; 5],
    /// Bit 0: background-color is `currentcolor`; bits 1..=4: border colours by side.
    current_color: u8,
    /// Border widths before zeroing for `border-style: none`.
    raw_border_width: [f32; 4],
    /// `line-height: <number>` factor, inherited as a number.
    line_height_factor: Option<f32>,
    font_basis: FontBasis,
    /// The after-change values (see `transition.rs`) of the inherited properties whose computed
    /// values are animated, on the element or on the ancestor it inherits them from: what a
    /// child that inherits one transitions to (CSS Transitions 1 §3: the after-change style
    /// inherits from the parent's after-change style). `None` without animated ancestors.
    anim_inherit: Option<Arc<Vec<(Prop, crate::AnimValue)>>>,
}

fn initial_extra() -> Extra {
    Extra {
        current_color: 0b11110,
        raw_border_width: [MEDIUM_BORDER_WIDTH; 4],
        line_height_factor: None,
        font_basis: FontBasis::Keyword(MEDIUM_FONT_SIZE),
        relative: Default::default(),
        anim_inherit: None,
    }
}

/// A mask list property: `inherit` takes the parent's layers, a value is computed, anything
/// else (initial or unset) is the empty list, which repeats the initial value.
fn mask_list<T>(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    p: Prop,
    inherit: impl FnOnce() -> Vec<T>,
    value: impl FnOnce(&Value) -> Vec<T>,
) -> Vec<T> {
    match act(cascaded, p) {
        Act::Inherit => inherit(),
        Act::Value(v) => value(v),
        Act::Initial => Vec::new(),
    }
}

/// A computed `image-set()` whose option is chosen for `dpr`.
fn select_image_set(set: &crate::ImageSet, dpr: f32) -> std::sync::Arc<crate::ImageSet> {
    std::sync::Arc::new(crate::ImageSet {
        options: set.options.clone(),
        chosen: crate::image_set::select(&set.options, dpr),
    })
}

/// The mask layers (CSS Masking 1 §6): `mask-image` sets the layer count, the other lists
/// repeat or are truncated to it. Empty when no layer has an image. Not inherited.
fn compute_mask(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
    ctx: &Ctx,
    color: Color,
    dark: bool,
) -> Vec<MaskLayerStyle> {
    fn at<T: Clone>(list: &[T], i: usize, initial: T) -> T {
        if list.is_empty() {
            initial
        } else {
            list[i % list.len()].clone()
        }
    }
    let pm = &parent.mask;
    // Each layer's image: its gradient, or the URL of an image reference.
    type MaskImage = (
        Option<Gradient>,
        Option<std::sync::Arc<str>>,
        Option<std::sync::Arc<crate::ImageSet>>,
    );
    let images: Vec<MaskImage> = mask_list(
        cascaded,
        Prop::MaskImage,
        || {
            pm.iter()
                .map(|l| (l.image.clone(), l.url.clone(), l.source_set.clone()))
                .collect()
        },
        |v| match v {
            Value::MaskImage(l) => l
                .iter()
                .map(|s| match s {
                    None => (None, None, None),
                    Some(crate::border_image::SpecSource::Set(s)) => {
                        let set = select_image_set(s, ctx.dpr);
                        (None, set.chosen().map(|o| o.url.clone()), Some(set))
                    }
                    Some(crate::border_image::SpecSource::Gradient(g)) => {
                        (Some(g.compute(ctx, color, dark)), None, None)
                    }
                    Some(crate::border_image::SpecSource::Url(u)) => {
                        (None, Some(std::sync::Arc::from(u.as_str())), None)
                    }
                })
                .collect(),
            _ => Vec::new(),
        },
    );
    if images
        .iter()
        .all(|(g, u, set)| g.is_none() && u.is_none() && set.is_none())
    {
        return Vec::new();
    }
    let modes = mask_list(
        cascaded,
        Prop::MaskMode,
        || pm.iter().map(|l| l.mode).collect(),
        |v| match v {
            Value::MaskMode(l) => l.clone(),
            _ => Vec::new(),
        },
    );
    let sizes = mask_list(
        cascaded,
        Prop::MaskSize,
        || pm.iter().map(|l| l.size.clone()).collect(),
        |v| match v {
            Value::BgSize(l) => l.iter().map(|z| z.compute(ctx)).collect(),
            _ => Vec::new(),
        },
    );
    let repeats = mask_list(
        cascaded,
        Prop::MaskRepeat,
        || pm.iter().map(|l| l.repeat).collect(),
        |v| match v {
            Value::BgRepeat(l) => l.clone(),
            _ => Vec::new(),
        },
    );
    let origins = mask_list(
        cascaded,
        Prop::MaskOrigin,
        || pm.iter().map(|l| l.origin).collect(),
        |v| match v {
            Value::BgBox(l) => l.clone(),
            _ => Vec::new(),
        },
    );
    let clips = mask_list(
        cascaded,
        Prop::MaskClip,
        || pm.iter().map(|l| l.clip).collect(),
        |v| match v {
            Value::MaskClip(l) => l.clone(),
            _ => Vec::new(),
        },
    );
    let composites = mask_list(
        cascaded,
        Prop::MaskComposite,
        || pm.iter().map(|l| l.composite).collect(),
        |v| match v {
            Value::MaskComposite(l) => l.clone(),
            _ => Vec::new(),
        },
    );
    let positions: Vec<GradientPoint> = mask_list(
        cascaded,
        Prop::MaskPosition,
        || pm.iter().map(|l| l.position).collect(),
        |v| match v {
            Value::MaskPos(l) => l
                .iter()
                .map(|p| {
                    let (x_percent, x_px) = p.x.compute(ctx);
                    let (y_percent, y_px) = p.y.compute(ctx);
                    GradientPoint {
                        x_percent,
                        x_px,
                        y_percent,
                        y_px,
                    }
                })
                .collect(),
            _ => Vec::new(),
        },
    );
    let zero = GradientPoint {
        x_percent: 0.0,
        x_px: 0.0,
        y_percent: 0.0,
        y_px: 0.0,
    };
    images
        .into_iter()
        .enumerate()
        .map(|(i, (image, url, source_set))| MaskLayerStyle {
            source_set,
            image,
            url,
            mode: at(&modes, i, MaskMode::MatchSource),
            size: at(
                &sizes,
                i,
                BackgroundSize::Dims(BackgroundSizeDim::Auto, BackgroundSizeDim::Auto),
            ),
            position: at(&positions, i, zero),
            repeat: at(
                &repeats,
                i,
                BackgroundRepeat {
                    x: BackgroundRepeatStyle::Repeat,
                    y: BackgroundRepeatStyle::Repeat,
                },
            ),
            origin: at(&origins, i, BackgroundBox::BorderBox),
            clip: at(&clips, i, Some(BackgroundBox::BorderBox)),
            composite: at(&composites, i, MaskComposite::Add),
        })
        .collect()
}

/// The cascaded value of every longhand of one element or generated box (`None`: no
/// declaration won). With a slot per longhand it is tens of KB, so it lives on the heap and is
/// built in place there: moving or returning it by value would copy all of it.
type Cascaded = Box<[Option<DeclValue>; PROP_COUNT]>;

/// A [`Cascaded`] with every slot empty.
fn empty_cascaded() -> Cascaded {
    let slots: Box<[Option<DeclValue>]> = (0..PROP_COUNT).map(|_| None).collect();
    match slots.try_into() {
        Ok(slots) => slots,
        // The iterator yields exactly `PROP_COUNT` slots.
        Err(_) => unreachable!("PROP_COUNT slots"),
    }
}

/// Empty [`Cascaded`] buffers for reuse by the next elements: a fresh one is a large allocation,
/// and dropping one visits every slot. Every buffer in the pool has all slots empty.
#[derive(Default)]
struct CascadedPool(Vec<Cascaded>);

impl CascadedPool {
    /// A buffer with every slot empty.
    fn take(&mut self) -> Cascaded {
        self.0.pop().unwrap_or_else(empty_cascaded)
    }
    /// Empties `cascaded` and keeps it for reuse.
    fn give(&mut self, mut cascaded: Cascaded) {
        for slot in cascaded.iter_mut() {
            if slot.is_some() {
                *slot = None;
            }
        }
        self.0.push(cascaded);
    }
}

/// Properties that scripts often change or animate, and that nothing below the element takes from
/// it unless it says `inherit`: while nothing does (see [`StyledDocument::inherits`]), a change of these alone
/// recomputes no child.
const LONERS: [Prop; 24] = [
    Prop::Opacity,
    Prop::Transform,
    Prop::BackgroundColor,
    Prop::Translate,
    Prop::Rotate,
    Prop::Scale,
    Prop::Width,
    Prop::Height,
    Prop::MinWidth,
    Prop::MinHeight,
    Prop::MaxWidth,
    Prop::MaxHeight,
    Prop::MarginTop,
    Prop::MarginRight,
    Prop::MarginBottom,
    Prop::MarginLeft,
    Prop::PaddingTop,
    Prop::PaddingRight,
    Prop::PaddingBottom,
    Prop::PaddingLeft,
    Prop::Top,
    Prop::Right,
    Prop::Bottom,
    Prop::Left,
];

/// The bit of `p` among the [`LONERS`], 0 for any other property.
fn loner(p: Prop) -> u32 {
    LONERS.iter().position(|&l| l == p).map_or(0, |i| 1 << i)
}

/// The [`LONERS`] that `cascaded` takes from the parent by `inherit`.
fn inherited_loners(cascaded: &Cascaded) -> u32 {
    LONERS
        .into_iter()
        .filter(|&p| matches!(cascaded[p as usize], Some(DeclValue::Inherit)))
        .fold(0, |bits, p| bits | loner(p))
}

/// Whether `old` and `new` differ in nothing but [`LONERS`] that are not in `inherits`.
fn only_loners_differ(old: &ComputedStyle, new: &ComputedStyle, inherits: u32) -> bool {
    use crate::transition::{read, write};
    let mut old = old.clone();
    for p in LONERS.into_iter().filter(|&p| loner(p) & inherits == 0) {
        if let Some(v) = read(new, p) {
            write(&mut old, p, &v);
        }
    }
    old == *new
}

enum Act<'a> {
    Inherit,
    Initial,
    Value(&'a Value),
}

fn act<'a>(cascaded: &'a [Option<DeclValue>; PROP_COUNT], p: Prop) -> Act<'a> {
    match &cascaded[p as usize] {
        // `revert` / `revert-layer` are resolved in `cascade_declarations`; one that is left
        // (it cannot be) would count as `unset`.
        None | Some(DeclValue::Unset | DeclValue::Revert | DeclValue::RevertLayer) => {
            if p.is_inherited() {
                Act::Inherit
            } else {
                Act::Initial
            }
        }
        Some(DeclValue::Inherit) => Act::Inherit,
        Some(DeclValue::Initial) => Act::Initial,
        Some(DeclValue::Specified(v)) => Act::Value(v),
    }
}

/// Compute sparse tracks against the non-animated cascade. Equal offsets form
/// one declaration block. The animation origin sits below important declarations.
/// `cascaded` lends its slots to the keyframes and is as before afterwards.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn resolve_animations(
    style: &mut ComputedStyle,
    cascaded: &mut Cascaded,
    important: &Priority,
    views: &Views<'_, '_>,
    v: &VarEnv<'_>,
    pextra: &Extra,
    palette_rules: FontRules<'_>,
    hasher: &RandomState,
    var_budget: &mut Budget,
    left: &mut usize,
    marker: bool,
    web: &[lode_dom::WebAnimation],
    pseudo: Option<crate::PseudoElement>,
) -> u32 {
    let mut inherits = 0;
    use crate::animation::{Composite, Part, Track, variables};
    let vars = important.base.as_ref().unwrap_or(v.vars);
    use crate::transition::{is_animatable, read};
    let default = crate::AnimationStyle::default();
    let a = style.animation.as_deref().unwrap_or(&default);
    let mut effects = Vec::new();
    let ctx = Ctx::with_ratios(style.font_size, v.rem, v.vp, unit_ratios(v.fonts, style))
        .with_cq(v.cq)
        .with_lh(line_height_px(v.fonts, style))
        .with_rlh(v.rlh);
    let rc = RegCtx {
        reg: v.reg,
        ctx: Some(ctx),
        env: v.env,
        attrs: Some((v.doc, v.el)),
        siblings: Some(v.sibling_index),
        vp: v.vp,
    };
    let flow = crate::logical::flow_index(style.writing_mode, style.direction);
    let target = crate::animation::pseudo_name(pseudo);
    let web_frames: Vec<_> = web
        .iter()
        .filter(|w| w.css.is_none() && !w.cancelled && pseudo.is_none())
        .map(crate::animation::web_effect)
        .collect();
    let edited: Vec<_> = web
        .iter()
        .filter(|w| {
            w.css.is_some() && w.pseudo == target && w.edited && !w.cancelled && !w.transition
        })
        .map(|w| (w.id, crate::animation::web_effect(w).1))
        .collect();
    let css = a.specs().filter_map(|mut e| {
        let rule = views.keyframes(&e.name)?;
        if let Some(w) = web.iter().find(|w| {
            !w.transition
                && w.pseudo == target
                && w.css
                    .as_ref()
                    .is_some_and(|(n, i)| *i == e.slot && n == e.name.as_ref())
        }) {
            if w.cancelled {
                return None;
            }
            e.apply_control(w);
            if let Some((_, rule)) = edited.iter().find(|(id, _)| *id == w.id) {
                return Some((e, rule));
            }
        }
        Some((e, rule))
    });
    let allow_keywords = style.interpolate_size == crate::InterpolateSize::AllowKeywords;
    for (mut spec, rule) in css.chain(web_frames.iter().map(|(e, r)| (e.clone(), r))) {
        spec.allow_keywords = allow_keywords;
        let cost = 1 + rule
            .frames
            .iter()
            .map(|(_, ds)| 1 + ds.len())
            .sum::<usize>();
        if cost > *left {
            continue;
        }
        *left -= cost;
        let mut tracks: Vec<Track> = Vec::new();
        let mut var_tracks: Vec<variables::VariableTrack> = Vec::new();
        let mut initial_timing = None;
        let mut composition = Vec::new();
        for group in rule.frames.chunk_by(|x, y| x.0 == y.0) {
            let offset = group[0].0;
            let mut declared = Vec::new();
            // The properties of the keyframe, with what was cascaded for them.
            let mut props: Vec<(Prop, Option<DeclValue>)> = Vec::new();
            let mut timing = None;
            let mut pending_cache: PendingCache = Vec::new();
            var_budget.start_element();
            for d in group.iter().flat_map(|(_, ds)| ds.iter()) {
                let k = match &d.kind {
                    DeclKind::Logical(xs) => &xs[flow],
                    k => k,
                };
                let (p, val) = match k {
                    DeclKind::Custom(name, value) => {
                        declared.push((name, value));
                        continue;
                    }
                    DeclKind::Longhand(p, v) => (*p, v.clone()),
                    DeclKind::Pending(p, pending) => (
                        *p,
                        resolve_pending(
                            *p,
                            pending,
                            v.vars,
                            &rc,
                            hasher,
                            var_budget,
                            &mut pending_cache,
                        ),
                    ),
                    _ => continue,
                };
                if p == Prop::AnimationComposition {
                    if let DeclValue::Specified(Value::ScrollAnimation(
                        crate::AnimationValue::Composition(list),
                    )) = &val
                        && let Some(&op) = list.first()
                    {
                        composition.retain(|&(at, _)| at != offset);
                        composition.push((offset, op));
                    }
                    continue;
                }
                if p == Prop::AnimationTimingFunction {
                    if let DeclValue::Specified(Value::Animation(list)) = &val
                        && let Some(Part::Timing(t)) = list.first()
                    {
                        timing = Some(t.clone())
                    }
                    continue;
                }
                if !is_animatable(p)
                    || important.props.contains(&p)
                    || (marker && !MARKER_PROPS.contains(&p))
                {
                    continue;
                }
                if matches!(val, DeclValue::Inherit) {
                    inherits |= loner(p);
                }
                let before = cascaded[p as usize].replace(val);
                if !props.iter().any(|(q, _)| *q == p) {
                    props.push((p, before));
                }
            }
            if !declared.is_empty() {
                let resolved = compute_element_vars(vars, vars, &declared, &rc, hasher, var_budget);
                for (name, _) in declared {
                    let value = variables::value(&resolved, v.reg, hasher, name);
                    let point = (offset, value, timing.clone());
                    if let Some(track) = var_tracks.iter_mut().find(|t| t.prop.0 == *name) {
                        if track.points.last().is_none_or(|last| last.0 != offset) {
                            track.points.push(point);
                        }
                    } else {
                        var_tracks.push(Track {
                            prop: (name.clone(), variables::kind(v.reg, name)),
                            base: None,
                            implicit_start: false,
                            implicit_end: false,
                            points: vec![point],
                        });
                    }
                }
            }
            if offset == 0. {
                initial_timing = timing.clone();
            }
            if props.is_empty() {
                continue;
            }
            let (computed, _) = compute_element(
                cascaded,
                v.parent,
                pextra,
                v.rem,
                v.rlh,
                v.root,
                v.vp,
                v.cq,
                v.fonts,
                palette_rules,
            );
            for (p, before) in props {
                cascaded[p as usize] = before;
                if let Some(value) = read(&computed, p) {
                    let point = (offset, value, timing.clone());
                    if let Some(track) = tracks.iter_mut().find(|t| t.prop == p) {
                        track.points.push(point);
                    } else {
                        tracks.push(Track {
                            prop: p,
                            base: None,
                            implicit_start: false,
                            implicit_end: false,
                            points: vec![point],
                        });
                    }
                }
            }
        }
        tracks.retain_mut(|track| {
            let Some(underlying) = read(style, track.prop) else {
                return false;
            };
            if spec.composite != Composite::Replace
                || !spec.composition.is_empty()
                || !composition.is_empty()
                || spec
                    .control
                    .as_ref()
                    .is_some_and(|c| c.iteration_accumulate)
            {
                track.base = Some(Arc::new(underlying.clone()));
            }
            if track.points[0].0 != 0. {
                track.implicit_start = true;
                track
                    .points
                    .insert(0, (0., underlying.clone(), initial_timing.clone()));
            }
            if track.points.last().is_some_and(|p| p.0 != 1.) {
                track.implicit_end = true;
                track.points.push((1., underlying, None));
            }
            true
        });
        for track in &mut var_tracks {
            let value = variables::value(vars, v.reg, hasher, &track.prop.0);
            track.base = Some(Arc::new(value.clone()));
            if track.points[0].0 != 0. {
                track.implicit_start = true;
                track
                    .points
                    .insert(0, (0., value.clone(), initial_timing.clone()));
            }
            if track.points.last().is_some_and(|p| p.0 != 1.) {
                track.implicit_end = true;
                track.points.push((1., value, None));
            }
        }
        // Script's own keyframes brought theirs.
        if spec.composition.is_empty() {
            spec.composition = composition.into();
        }
        spec.variables = var_tracks.into();
        spec.tracks = tracks.into();
        effects.push(spec);
    }
    if !effects.is_empty() {
        Arc::make_mut(style.animation.get_or_insert_with(Default::default)).effects = effects;
    }
    inherits
}

fn compute_animation(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
    ctx: &Ctx,
) -> Option<Arc<crate::AnimationStyle>> {
    let mut out: Option<crate::AnimationStyle> = None;
    for (i, p) in crate::animation::PROPS.into_iter().enumerate() {
        let v = match act(cascaded, p) {
            Act::Value(Value::Animation(v)) => v.clone(),
            Act::Inherit => match parent.animation.as_ref().and_then(|a| a.lists[i].clone()) {
                Some(v) => v,
                None => continue,
            },
            _ => continue,
        };
        out.get_or_insert_with(Default::default).lists[i] = Some(v);
    }
    match act(cascaded, Prop::AnimationComposition) {
        Act::Value(Value::ScrollAnimation(crate::AnimationValue::Composition(v))) => {
            out.get_or_insert_with(Default::default).composition = v.clone();
        }
        Act::Inherit => {
            if let Some(a) = &parent.animation {
                out.get_or_insert_with(Default::default).composition = a.composition.clone();
            }
        }
        _ => {}
    }
    match act(cascaded, Prop::AnimationTimeline) {
        Act::Value(Value::ScrollAnimation(crate::AnimationValue::Timeline(v))) => {
            out.get_or_insert_with(Default::default).timeline = v.clone();
        }
        Act::Inherit => {
            if let Some(a) = &parent.animation {
                out.get_or_insert_with(Default::default).timeline = a.timeline.clone();
            }
        }
        _ => {}
    }
    match act(cascaded, Prop::AnimationRangeStart) {
        Act::Value(Value::ScrollAnimation(crate::AnimationValue::RangeStart(v))) => {
            out.get_or_insert_with(Default::default).range_start =
                v.iter().map(|r| r.map(|v| resolve_lp(v, ctx))).collect();
        }
        Act::Inherit => {
            if let Some(a) = &parent.animation {
                out.get_or_insert_with(Default::default).range_start = a.range_start.clone();
            }
        }
        _ => {}
    }
    match act(cascaded, Prop::AnimationRangeEnd) {
        Act::Value(Value::ScrollAnimation(crate::AnimationValue::RangeEnd(v))) => {
            out.get_or_insert_with(Default::default).range_end =
                v.iter().map(|r| r.map(|v| resolve_lp(v, ctx))).collect();
        }
        Act::Inherit => {
            if let Some(a) = &parent.animation {
                out.get_or_insert_with(Default::default).range_end = a.range_end.clone();
            }
        }
        _ => {}
    }
    if let Some(a) = &mut out {
        for (i, slot) in a.lists.iter_mut().enumerate() {
            if let Some(list) = slot {
                *list = list
                    .iter()
                    .map(|p| p.resolve(ctx, i == 1))
                    .collect::<Vec<_>>()
                    .into();
            }
        }
    }
    out.map(Arc::new)
}

/// The `scroll-timeline-*` longhands; `None` when all are initial.
fn compute_scroll_timeline(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
) -> Option<Arc<crate::ScrollTimelineStyle>> {
    let mut out: Option<crate::ScrollTimelineStyle> = None;
    match act(cascaded, Prop::ScrollTimelineName) {
        Act::Inherit => {
            if let Some(t) = &parent.scroll_timeline {
                out.get_or_insert_with(Default::default).names = t.names.clone();
            }
        }
        Act::Value(Value::ScrollAnimation(crate::AnimationValue::ScrollNames(n))) => {
            out.get_or_insert_with(Default::default).names = n.clone();
        }
        _ => {}
    }
    match act(cascaded, Prop::ScrollTimelineAxis) {
        Act::Inherit => {
            if let Some(t) = &parent.scroll_timeline {
                out.get_or_insert_with(Default::default).axes = t.axes.clone();
            }
        }
        Act::Value(Value::ScrollAnimation(crate::AnimationValue::ScrollAxes(a))) => {
            out.get_or_insert_with(Default::default).axes = a.clone();
        }
        _ => {}
    }
    out.filter(|t| *t != crate::ScrollTimelineStyle::default())
        .map(Arc::new)
}

/// The `view-timeline-*` longhands and `timeline-scope`; `None` when all are initial.
fn compute_view_timeline(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
) -> Option<Arc<crate::ViewTimelineStyle>> {
    let mut out: Option<crate::ViewTimelineStyle> = None;
    match act(cascaded, Prop::ViewTimelineName) {
        Act::Inherit => {
            if let Some(t) = &parent.view_timeline {
                out.get_or_insert_with(Default::default).names = t.names.clone();
            }
        }
        Act::Value(Value::ScrollAnimation(crate::AnimationValue::ViewNames(n))) => {
            out.get_or_insert_with(Default::default).names = n.clone();
        }
        _ => {}
    }
    match act(cascaded, Prop::TimelineScope) {
        Act::Inherit => {
            if let Some(t) = &parent.view_timeline {
                out.get_or_insert_with(Default::default).scope = t.scope.clone();
            }
        }
        Act::Value(Value::ScrollAnimation(crate::AnimationValue::Scope(v))) => {
            out.get_or_insert_with(Default::default).scope = v.clone();
        }
        _ => {}
    }
    match act(cascaded, Prop::ViewTimelineAxis) {
        Act::Inherit => {
            if let Some(t) = &parent.view_timeline {
                out.get_or_insert_with(Default::default).axes = t.axes.clone();
            }
        }
        Act::Value(Value::ScrollAnimation(crate::AnimationValue::ViewAxes(a))) => {
            out.get_or_insert_with(Default::default).axes = a.clone();
        }
        _ => {}
    }
    match act(cascaded, Prop::ViewTimelineInset) {
        Act::Inherit => {
            if let Some(t) = &parent.view_timeline {
                out.get_or_insert_with(Default::default).insets = t.insets.clone();
            }
        }
        Act::Value(Value::ScrollAnimation(crate::AnimationValue::ViewInsets(i))) => {
            out.get_or_insert_with(Default::default).insets = i.clone();
        }
        _ => {}
    }
    out.filter(|t| *t != crate::ViewTimelineStyle::default())
        .map(Arc::new)
}

fn compute_transition(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
) -> Option<Arc<crate::TransitionStyle>> {
    let mut out: Option<crate::TransitionStyle> = None;
    for (i, p) in crate::transition::TRANSITION_PROPS.iter().enumerate() {
        let v = match act(cascaded, *p) {
            Act::Initial => continue,
            Act::Inherit => match &parent.transition {
                Some(t) => t.longhand(i),
                None => continue,
            },
            Act::Value(Value::Transition(v)) => v.clone(),
            Act::Value(_) => continue,
        };
        out.get_or_insert_with(Default::default).set(i, &v);
    }
    out.filter(|t| *t != crate::TransitionStyle::default())
        .map(Arc::new)
}

fn pick<T>(e: &mut Edges<T>, s: Side) -> &mut T {
    match s {
        Side::Top => &mut e.top,
        Side::Right => &mut e.right,
        Side::Bottom => &mut e.bottom,
        Side::Left => &mut e.left,
    }
}

fn get<T: Clone>(e: &Edges<T>, s: Side) -> T {
    match s {
        Side::Top => e.top.clone(),
        Side::Right => e.right.clone(),
        Side::Bottom => e.bottom.clone(),
        Side::Left => e.left.clone(),
    }
}

/// A `calc()` with units resolved.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Resolved {
    Px(f32),
    Percent(f32),
    Calc(Calc),
}

/// The pixels of the non-percentage part of `l`.
pub(crate) fn lin_px(l: &Lin, ctx: &Ctx) -> f32 {
    linear(l, ctx).px
}

/// The px part and the percentage coefficient of `l`, units resolved in f64 without clamping.
fn linear_f64(l: &Lin, ctx: &Ctx) -> (f64, f64) {
    if l.ch != 0.0 || l.ex != 0.0 || l.lh != 0.0 || l.rlh != 0.0 {
        crate::values::note_font_unit();
    }
    let (fs, rem) = (f64::from(ctx.font_size), f64::from(ctx.rem));
    let (vw, vh) = (f64::from(ctx.vw), f64::from(ctx.vh));
    let (cqi, cqb) = (f64::from(ctx.cqi), f64::from(ctx.cqb));
    let (cqw, cqh) = (f64::from(ctx.cqw), f64::from(ctx.cqh));
    let px = l.px
        + l.em * fs
        + l.ch * f64::from(ctx.ch)
        + l.ex * f64::from(ctx.ex)
        + l.lh * f64::from(ctx.lh)
        + l.rlh * f64::from(ctx.rlh)
        + l.rem * rem
        + (l.vw * vw + l.vh * vh + l.vmin * vw.min(vh) + l.vmax * vw.max(vh)) / 100.0
        + l.cqw * cqw
        + l.cqh * cqh
        + l.cqi * cqi
        + l.cqb * cqb
        + l.cqmin * cqi.min(cqb)
        + l.cqmax * cqi.max(cqb);
    (px, l.pct)
}

fn linear(l: &Lin, ctx: &Ctx) -> Linear {
    let (px, percent) = linear_f64(l, ctx);
    Linear {
        px: clamp_length(px as f32),
        percent: clamp_length(percent as f32),
        anchor: std::array::from_fn(|i| clamp_length(l.anchor[i] as f32)),
    }
}

/// `v` clamped to the computed length range: NaN becomes 0, infinities clamp to ±MAX_LENGTH.
fn clamp_length_f64(v: f64) -> f32 {
    let max = f64::from(MAX_LENGTH);
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-max, max) as f32
    }
}

/// Evaluates `c` with units resolved against `ctx` (and percentages against `base`, `None`
/// when the basis is unknown). `None` when the expression is not evaluable this way (anchors,
/// `size`, or an unknown percentage basis).
pub(crate) fn scalc_f64(c: &SCalc, ctx: &Ctx, base: Option<f64>) -> Option<f64> {
    if c.has_anchor() || c.has_size() {
        return None;
    }
    let at = |l: &Lin| -> Option<f64> {
        let (px, pct) = linear_f64(l, ctx);
        if pct != 0.0 && base.is_none() {
            return None;
        }
        Some(px + pct / 100.0 * base.unwrap_or(0.0))
    };
    c.eval_with(&at)
}

/// Drops the lines that cannot matter: for a `min` side (`keep_small`) any line that is at
/// least as large as another in both coordinates, for a `max` side the reverse.
fn reduce(items: &[Lin], ctx: &Ctx, keep_small: bool) -> Vec<Linear> {
    let le = |a: &Linear, b: &Linear| {
        a.px <= b.px
            && a.percent <= b.percent
            && a.anchor.iter().zip(b.anchor.iter()).all(|(x, y)| x <= y)
    };
    let mut kept: Vec<Linear> = Vec::new();
    for x in items.iter().map(|l| linear(l, ctx)) {
        let dominated = |a: &Linear, b: &Linear| if keep_small { le(a, b) } else { le(b, a) };
        if kept.iter().any(|k| dominated(k, &x)) {
            continue;
        }
        kept.retain(|k| !dominated(&x, k));
        kept.push(x);
    }
    kept
}

/// The units of `c` in px; percentages stay.
fn computed_calc(c: &SCalc, ctx: &Ctx) -> Calc {
    let anchors: Vec<crate::AnchorTerm> = if c.has_anchor() {
        c.anchors
            .iter()
            .map(|t| match t {
                crate::properties::AnchorTermSpec::Anchor(a) => {
                    crate::AnchorTerm::Anchor(resolve_anchor_function(a, ctx))
                }
                crate::properties::AnchorTermSpec::AnchorSize(a) => {
                    crate::AnchorTerm::AnchorSize(resolve_anchor_size_fn(a, ctx))
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    computed_calc_with(c, ctx, &anchors)
}

fn computed_calc_with(c: &SCalc, ctx: &Ctx, anchors: &[crate::AnchorTerm]) -> Calc {
    let lo = reduce(&c.lo, ctx, false);
    let hi = reduce(&c.hi, ctx, true);
    let pair = |v: &[Linear]| [v.first().copied(), v.get(1).copied()];
    Calc {
        value: linear(&c.value, ctx),
        lo: pair(&lo),
        hi: pair(&hi),
        nl: c.nl.as_deref().map(|n| Nl {
            op: n.op,
            k: clamp_length(n.k as f32),
            a: linear(&n.a, ctx),
            b: linear(&n.b, ctx),
        }),
        hypot: c.hypot.as_ref().map(|h| {
            Box::new(Hypot {
                k: clamp_length(h.k as f32),
                args: h.args.iter().map(|a| linear(a, ctx)).collect(),
            })
        }),
        term: c.term.as_ref().map(|t| {
            Box::new(crate::Term {
                op: t.op,
                k: clamp_length(t.k as f32),
                args: t
                    .args
                    .iter()
                    .map(|a| computed_calc_with(a, ctx, anchors))
                    .collect(),
            })
        }),
        anchors: anchors.to_vec(),
    }
}

pub(crate) fn resolve_calc(c: &SCalc, ctx: &Ctx) -> Resolved {
    if !c.has_anchor()
        && !c.has_percent()
        && !c.has_size()
        && let Some(v) = scalc_f64(c, ctx, None)
    {
        return Resolved::Px(clamp_length_f64(v));
    }
    let calc = computed_calc(c, ctx);
    if c.has_anchor() {
        Resolved::Calc(calc)
    } else if !c.has_percent() {
        Resolved::Px(calc.resolve(0.0))
    } else if calc.is_linear() && calc.value.px == 0.0 {
        Resolved::Percent(calc.value.percent)
    } else {
        Resolved::Calc(calc)
    }
}

/// A computed `calc()` against a known basis (font-size and line-height percentages).
pub(crate) fn calc_px(c: &SCalc, ctx: &Ctx, base: f32) -> f32 {
    if let Some(v) = scalc_f64(c, ctx, Some(f64::from(base))) {
        return clamp_length_f64(v);
    }
    match resolve_calc(c, ctx) {
        Resolved::Px(p) => p,
        Resolved::Percent(p) => p / 100.0 * base,
        Resolved::Calc(c) => c.resolve(base),
    }
}

pub(crate) fn resolve_lp(v: &Lp, ctx: &Ctx) -> LengthPercentage {
    match v {
        Lp::Len(l) => LengthPercentage::Px(clamp_length(l.resolve(ctx))),
        Lp::Percent(p) => LengthPercentage::Percent(clamp_length(*p)),
        Lp::Calc(c) => match resolve_calc(c, ctx) {
            Resolved::Px(p) => LengthPercentage::Px(p),
            Resolved::Percent(p) => LengthPercentage::Percent(p),
            Resolved::Calc(c) => LengthPercentage::calc(c),
        },
    }
}

/// The computed `border-image-*` longhands (CSS Backgrounds 3 §6): lengths in px (percentages
/// of the border image area stay for the paint stage), the gradient with `currentcolor`
/// resolved.
fn compute_border_image(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
    ctx: &Ctx,
    color: Color,
    dark: bool,
) -> BorderImage {
    let mut b = BorderImage::default();
    match act(cascaded, Prop::BorderImageSource) {
        Act::Inherit => {
            b.source = parent.border_image.source.clone();
            b.source_url = parent.border_image.source_url.clone();
            b.source_set = parent.border_image.source_set.clone();
        }
        Act::Value(Value::BorderImageSource(s)) => match s {
            Some(crate::border_image::SpecSource::Gradient(g)) => {
                b.source = Some(g.compute(ctx, color, dark));
            }
            Some(crate::border_image::SpecSource::Set(s)) => {
                let set = select_image_set(s, ctx.dpr);
                b.source_url = set.chosen().map(|o| o.url.clone());
                b.source_set = Some(set);
            }
            Some(crate::border_image::SpecSource::Url(u)) => b.source_url = Some(u.as_str().into()),
            None => {}
        },
        _ => {}
    }
    match act(cascaded, Prop::BorderImageSlice) {
        Act::Inherit => {
            b.slice = parent.border_image.slice;
            b.fill = parent.border_image.fill;
        }
        Act::Value(Value::BorderImageSlice(v)) => {
            b.slice = v.sides.map(|n| match n {
                BorderImageSlice::Number(v) => BorderImageSlice::Number(clamp_non_negative(v)),
                BorderImageSlice::Percent(v) => BorderImageSlice::Percent(clamp_non_negative(v)),
            });
            b.fill = v.fill;
        }
        _ => {}
    }
    match act(cascaded, Prop::BorderImageWidth) {
        Act::Inherit => b.width = parent.border_image.width.clone(),
        Act::Value(Value::BorderImageWidth(v)) => {
            b.width = v.each_ref().map(|w| match w {
                SpecWidth::Number(n) => {
                    BorderImageWidth::Number(clamp_non_negative(n.resolve(ctx)))
                }
                SpecWidth::Auto => BorderImageWidth::Auto,
                SpecWidth::Lp(l) => BorderImageWidth::Length(match resolve_lp(l, ctx) {
                    LengthPercentage::Px(p) => LengthPercentage::Px(clamp_non_negative(p)),
                    LengthPercentage::Percent(p) => {
                        LengthPercentage::Percent(clamp_non_negative(p))
                    }
                    c => c,
                }),
            });
        }
        _ => {}
    }
    match act(cascaded, Prop::BorderImageOutset) {
        Act::Inherit => b.outset = parent.border_image.outset,
        Act::Value(Value::BorderImageOutset(v)) => {
            b.outset = v.each_ref().map(|o| match o {
                SpecOutset::Number(n) => {
                    BorderImageOutset::Number(clamp_non_negative(n.resolve(ctx)))
                }
                SpecOutset::Len(l) => BorderImageOutset::Px(clamp_non_negative(l.resolve(ctx))),
                SpecOutset::Calc(Lp::Calc(c)) => {
                    BorderImageOutset::Px(clamp_non_negative(calc_px(c, ctx, 0.0)))
                }
                SpecOutset::Calc(_) => BorderImageOutset::Px(0.0),
            });
        }
        _ => {}
    }
    match act(cascaded, Prop::BorderImageRepeat) {
        Act::Inherit => b.repeat = parent.border_image.repeat,
        Act::Value(Value::BorderImageRepeat(v)) => b.repeat = *v,
        _ => {}
    }
    b
}

/// The computed `mask-border-*` longhands (CSS Masking 1 §8): like `border-image`, with the
/// mask-border initial values (`slice` 0, `width` auto, `mode` alpha) and a mode.
fn compute_mask_border(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
    ctx: &Ctx,
    color: Color,
    dark: bool,
) -> crate::MaskBorder {
    let mut b = crate::MaskBorder::default();
    match act(cascaded, Prop::MaskBorderSource) {
        Act::Inherit => {
            b.source = parent.mask_border.source.clone();
            b.source_url = parent.mask_border.source_url.clone();
            b.source_set = parent.mask_border.source_set.clone();
        }
        Act::Value(Value::BorderImageSource(s)) => match s {
            Some(crate::border_image::SpecSource::Gradient(g)) => {
                b.source = Some(g.compute(ctx, color, dark));
            }
            Some(crate::border_image::SpecSource::Set(s)) => {
                let set = select_image_set(s, ctx.dpr);
                b.source_url = set.chosen().map(|o| o.url.clone());
                b.source_set = Some(set);
            }
            Some(crate::border_image::SpecSource::Url(u)) => b.source_url = Some(u.as_str().into()),
            None => {}
        },
        _ => {}
    }
    match act(cascaded, Prop::MaskBorderSlice) {
        Act::Inherit => {
            b.slice = parent.mask_border.slice;
            b.fill = parent.mask_border.fill;
        }
        Act::Value(Value::BorderImageSlice(v)) => {
            b.slice = v.sides.map(|n| match n {
                BorderImageSlice::Number(v) => BorderImageSlice::Number(clamp_non_negative(v)),
                BorderImageSlice::Percent(v) => BorderImageSlice::Percent(clamp_non_negative(v)),
            });
            b.fill = v.fill;
        }
        _ => {}
    }
    match act(cascaded, Prop::MaskBorderWidth) {
        Act::Inherit => b.width = parent.mask_border.width.clone(),
        Act::Value(Value::BorderImageWidth(v)) => {
            b.width = v.each_ref().map(|w| match w {
                SpecWidth::Number(n) => {
                    BorderImageWidth::Number(clamp_non_negative(n.resolve(ctx)))
                }
                SpecWidth::Auto => BorderImageWidth::Auto,
                SpecWidth::Lp(l) => BorderImageWidth::Length(match resolve_lp(l, ctx) {
                    LengthPercentage::Px(p) => LengthPercentage::Px(clamp_non_negative(p)),
                    LengthPercentage::Percent(p) => {
                        LengthPercentage::Percent(clamp_non_negative(p))
                    }
                    c => c,
                }),
            });
        }
        _ => {}
    }
    match act(cascaded, Prop::MaskBorderOutset) {
        Act::Inherit => b.outset = parent.mask_border.outset,
        Act::Value(Value::BorderImageOutset(v)) => {
            b.outset = v.each_ref().map(|o| match o {
                SpecOutset::Number(n) => {
                    BorderImageOutset::Number(clamp_non_negative(n.resolve(ctx)))
                }
                SpecOutset::Len(l) => BorderImageOutset::Px(clamp_non_negative(l.resolve(ctx))),
                SpecOutset::Calc(Lp::Calc(c)) => {
                    BorderImageOutset::Px(clamp_non_negative(calc_px(c, ctx, 0.0)))
                }
                SpecOutset::Calc(_) => BorderImageOutset::Px(0.0),
            });
        }
        _ => {}
    }
    match act(cascaded, Prop::MaskBorderRepeat) {
        Act::Inherit => b.repeat = parent.mask_border.repeat,
        Act::Value(Value::BorderImageRepeat(v)) => b.repeat = *v,
        _ => {}
    }
    match act(cascaded, Prop::MaskBorderMode) {
        Act::Inherit => b.mode = parent.mask_border.mode,
        Act::Value(Value::MaskBorderMode(v)) => b.mode = *v,
        _ => {}
    }
    b
}

/// A computed `<basic-shape>`: lengths resolved to px, percentages kept for the layout or
/// paint stage (they are of the reference box).
fn resolve_basic_shape(shape: &SpecShape, ctx: &Ctx) -> crate::BasicShape {
    use crate::{BasicShape, BorderRadius, ShapeRadius};
    let radius = |r: &SpecRadius| match r {
        SpecRadius::Len(l) => ShapeRadius::Length(resolve_radius(l, ctx)),
        SpecRadius::ClosestSide => ShapeRadius::ClosestSide,
        SpecRadius::FarthestSide => ShapeRadius::FarthestSide,
    };
    match shape {
        SpecShape::Inset { offsets, radius: r } => BasicShape::Inset {
            top: resolve_lp(&offsets[0], ctx),
            right: resolve_lp(&offsets[1], ctx),
            bottom: resolve_lp(&offsets[2], ctx),
            left: resolve_lp(&offsets[3], ctx),
            radius: Box::new(match r {
                None => BorderRadius::ZERO,
                Some([tl, tr, br, bl]) => {
                    let corner = |(h, v): &(Lp, Lp)| CornerRadius {
                        horizontal: resolve_radius(h, ctx),
                        vertical: resolve_radius(v, ctx),
                    };
                    BorderRadius {
                        top_left: corner(tl),
                        top_right: corner(tr),
                        bottom_right: corner(br),
                        bottom_left: corner(bl),
                    }
                }
            }),
        },
        SpecShape::Circle { radius: r, at } => BasicShape::Circle {
            radius: radius(r),
            x: resolve_lp(&at.0, ctx),
            y: resolve_lp(&at.1, ctx),
        },
        SpecShape::Ellipse { radii, at } => BasicShape::Ellipse {
            rx: radius(&radii.0),
            ry: radius(&radii.1),
            x: resolve_lp(&at.0, ctx),
            y: resolve_lp(&at.1, ctx),
        },
        SpecShape::Polygon { evenodd, points } => BasicShape::Polygon {
            evenodd: *evenodd,
            points: points
                .iter()
                .map(|(x, y)| (resolve_lp(x, ctx), resolve_lp(y, ctx)))
                .collect(),
        },
        SpecShape::Shape {
            evenodd,
            from,
            commands,
        } => {
            use crate::clip_path::{SpecControlFrom, SpecShapeCommand as C};
            use crate::{ShapeCommand as S, ShapeControl, ShapeControlFrom};
            let cp = |(x, y, from): &(Lp, Lp, SpecControlFrom)| ShapeControl {
                x: resolve_lp(x, ctx),
                y: resolve_lp(y, ctx),
                from: match from {
                    SpecControlFrom::Absolute => ShapeControlFrom::Absolute,
                    SpecControlFrom::FromStart => ShapeControlFrom::FromStart,
                    SpecControlFrom::FromOrigin => ShapeControlFrom::FromOrigin,
                    SpecControlFrom::FromEnd => ShapeControlFrom::FromEnd,
                },
            };
            let commands = commands
                .iter()
                .map(|c| match c {
                    C::Move { to, x, y } => S::Move {
                        to: *to,
                        x: resolve_lp(x, ctx),
                        y: resolve_lp(y, ctx),
                    },
                    C::Line { to, x, y } => S::Line {
                        to: *to,
                        x: resolve_lp(x, ctx),
                        y: resolve_lp(y, ctx),
                    },
                    C::HLine { to, x } => S::HLine {
                        to: *to,
                        x: resolve_lp(x, ctx),
                    },
                    C::VLine { to, y } => S::VLine {
                        to: *to,
                        y: resolve_lp(y, ctx),
                    },
                    C::Curve { to, x, y, controls } => S::Curve {
                        to: *to,
                        x: resolve_lp(x, ctx),
                        y: resolve_lp(y, ctx),
                        controls: controls.iter().map(cp).collect(),
                    },
                    C::Smooth { to, x, y, control } => S::Smooth {
                        to: *to,
                        x: resolve_lp(x, ctx),
                        y: resolve_lp(y, ctx),
                        control: control.as_ref().map(cp),
                    },
                    C::Arc {
                        to,
                        x,
                        y,
                        rx,
                        ry,
                        clockwise,
                        large,
                        rotate,
                    } => S::Arc {
                        to: *to,
                        x: resolve_lp(x, ctx),
                        y: resolve_lp(y, ctx),
                        rx: resolve_lp(rx, ctx),
                        ry: resolve_lp(ry, ctx),
                        clockwise: *clockwise,
                        large: *large,
                        rotate: *rotate,
                    },
                    C::Close => S::Close,
                })
                .collect();
            BasicShape::Shape {
                evenodd: *evenodd,
                from: (resolve_lp(&from.0, ctx), resolve_lp(&from.1, ctx)),
                commands,
            }
        }
    }
}

/// A computed `clip-path`: lengths resolved to px, percentages kept for the paint stage (they
/// are of the reference box).
fn resolve_clip_path(c: &SpecClipPath, ctx: &Ctx) -> crate::ClipPath {
    crate::ClipPath {
        shape: c.shape.as_ref().map(|s| resolve_basic_shape(s, ctx)),
        geometry_box: c.geometry_box,
    }
}

/// A computed `shape-outside`: lengths resolved to px, percentages kept for the layout stage
/// (they are of the reference box); gradient stops resolved against `color` and the colour
/// scheme.
fn resolve_shape_outside(
    c: &SpecShapeOutside,
    ctx: &Ctx,
    color: crate::Color,
    dark: bool,
) -> crate::ShapeOutside {
    let image = c.image.as_ref().map(|i| match i {
        crate::clip_path::SpecShapeImage::Gradient(g) => {
            crate::ShapeOutsideImage::Gradient(g.compute(ctx, color, dark))
        }
        crate::clip_path::SpecShapeImage::Url(u) => {
            crate::ShapeOutsideImage::Url(u.as_str().into())
        }
    });
    crate::ShapeOutside {
        shape: c.shape.as_ref().map(|s| resolve_basic_shape(s, ctx)),
        reference_box: c.reference_box,
        image,
    }
}

/// The computed `object-view-box` shape (CSS Images 5 §5.1): lengths resolved, `rect()`'s
/// `auto` as `0%` (top, left) or `100%` (right, bottom), percentages kept for layout and
/// paint.
fn resolve_view_box(v: &crate::object_view_box::SpecViewBox, ctx: &Ctx) -> crate::ObjectViewBox {
    use crate::ObjectViewBox;
    let l = |p: &Lp| resolve_lp(p, ctx);
    match v {
        crate::object_view_box::SpecViewBox::Inset {
            top,
            right,
            bottom,
            left,
        } => ObjectViewBox::Inset {
            top: l(top),
            right: l(right),
            bottom: l(bottom),
            left: l(left),
        },
        crate::object_view_box::SpecViewBox::Rect {
            top,
            right,
            bottom,
            left,
        } => {
            let edge = |v: &Option<Lp>, auto: f32| match v {
                Some(p) => l(p),
                None => LengthPercentage::Percent(auto),
            };
            ObjectViewBox::Rect {
                top: edge(top, 0.0),
                right: edge(right, 100.0),
                bottom: edge(bottom, 100.0),
                left: edge(left, 0.0),
            }
        }
        crate::object_view_box::SpecViewBox::Xywh {
            x,
            y,
            width,
            height,
        } => ObjectViewBox::Xywh {
            x: l(x),
            y: l(y),
            width: l(width),
            height: l(height),
        },
    }
}

/// A corner radius: a computed length-percentage that is never negative. A `calc()` that
/// mixes px and percentages stays a `Calc`; the paint stage floors it at 0 against the box.
fn resolve_radius(v: &Lp, ctx: &Ctx) -> LengthPercentage {
    match resolve_lp(v, ctx) {
        LengthPercentage::Px(p) => LengthPercentage::Px(clamp_non_negative(p)),
        LengthPercentage::Percent(p) => LengthPercentage::Percent(clamp_non_negative(p)),
        c @ LengthPercentage::Calc(_) => c,
    }
}

/// A computed `row-gap` / `column-gap`: a negative result of a `calc()` is clamped to 0 later,
/// where the percentage basis is known.
fn gap_value(a: Act<'_>, inherited: Gap, ctx: &Ctx) -> Gap {
    match a {
        Act::Inherit => inherited,
        Act::Value(Value::Gap(Some(v))) => Gap::Size(resolve_lp(v, ctx)),
        Act::Initial | Act::Value(_) => Gap::Normal,
    }
}

/// A computed `grid-auto-columns` / `-rows` list: lengths resolved to px, a negative result of
/// a `calc()` is clamped later, where the percentage basis is known.
fn track_list(a: Act<'_>, inherited: &[TrackSize], ctx: &Ctx) -> Vec<TrackSize> {
    match a {
        Act::Inherit => inherited.to_vec(),
        Act::Value(Value::GridTracks(v)) => v.iter().map(|t| track_size(t, ctx)).collect(),
        Act::Initial | Act::Value(_) => Vec::new(),
    }
}

/// A computed grid track breadth: a simplified `calc-size()` becomes a keyword or
/// length-percentage; a keyword basis stays a `TrackBreadth::CalcSize` for layout. A
/// `fit-content` basis matches the `fit-content(100%)` track function (available space clamp)
/// and a `stretch` basis an `auto` track.
fn track_breadth(b: &SpecBreadth, ctx: &Ctx, min: bool) -> TrackBreadth {
    match b {
        SpecBreadth::Length(lp) => TrackBreadth::Length(resolve_lp(lp, ctx)),
        SpecBreadth::FitContent(lp) => TrackBreadth::FitContent(resolve_lp(lp, ctx)),
        SpecBreadth::Fr(f) => TrackBreadth::Fr(clamp_non_negative(*f)),
        SpecBreadth::MinContent => TrackBreadth::MinContent,
        SpecBreadth::MaxContent => TrackBreadth::MaxContent,
        SpecBreadth::Auto => TrackBreadth::Auto,
        SpecBreadth::CalcSize(cs) => match resolve_calc_size(cs, ctx) {
            (lpa, SizeKeyword::None) => match lpa {
                LengthPercentageAuto::Auto => TrackBreadth::Auto,
                LengthPercentageAuto::Px(p) => TrackBreadth::Length(LengthPercentage::Px(p)),
                LengthPercentageAuto::Percent(p) => {
                    TrackBreadth::Length(LengthPercentage::Percent(p))
                }
                LengthPercentageAuto::Calc(c) => TrackBreadth::Length(LengthPercentage::Calc(c)),
                LengthPercentageAuto::Anchor(_) | LengthPercentageAuto::AnchorSize(_) => {
                    TrackBreadth::Auto
                }
            },
            (_, SizeKeyword::MinContent) => TrackBreadth::MinContent,
            (_, SizeKeyword::MaxContent) => TrackBreadth::MaxContent,
            (_, SizeKeyword::FitContent) if min => TrackBreadth::Auto,
            (_, SizeKeyword::FitContent) => {
                TrackBreadth::FitContent(LengthPercentage::Percent(100.0))
            }
            (_, SizeKeyword::Stretch) => TrackBreadth::Auto,
            (_, SizeKeyword::CalcSize(c)) => TrackBreadth::CalcSize(c),
            (_, SizeKeyword::FitContentLp(_) | SizeKeyword::StretchLp(_)) => TrackBreadth::Auto,
        },
    }
}

fn track_size(t: &SpecTrack, ctx: &Ctx) -> TrackSize {
    TrackSize {
        min: track_breadth(&t.min, ctx, true),
        max: track_breadth(&t.max, ctx, false),
    }
}

/// A computed `grid-template-columns` / `-rows`: the plain tracks, and the line names and auto
/// repeat if there are any.
fn template(
    a: Act<'_>,
    inherited: (&[TrackSize], &Option<Arc<TemplateExtra>>),
    ctx: &Ctx,
) -> (Vec<TrackSize>, Option<Arc<TemplateExtra>>) {
    match a {
        Act::Inherit => (inherited.0.to_vec(), inherited.1.clone()),
        Act::Value(Value::GridTemplate(SpecTemplate {
            tracks,
            names,
            repeat,
            subgrid,
            masonry,
            auto_names,
        })) => {
            let extra =
                (repeat.is_some() || !names.is_empty() || *subgrid || *masonry).then(|| {
                    Arc::new(TemplateExtra {
                        names: names.clone(),
                        repeat: repeat.as_ref().map(|r| AutoRepeat {
                            fit: r.fit,
                            at: r.at,
                            tracks: r.tracks.iter().map(|t| track_size(t, ctx)).collect(),
                            names: r.names.clone(),
                        }),
                        subgrid: *subgrid,
                        masonry: *masonry,
                        auto_names: auto_names.clone(),
                    })
                });
            (tracks.iter().map(|t| track_size(t, ctx)).collect(), extra)
        }
        Act::Initial | Act::Value(_) => (Vec::new(), None),
    }
}

fn grid_line(a: Act<'_>, inherited: &GridLine) -> GridLine {
    match a {
        Act::Inherit => inherited.clone(),
        Act::Value(Value::GridLine(l)) => l.clone(),
        Act::Initial | Act::Value(_) => GridLine::Auto,
    }
}

/// A size keyword, as stored for `width`-like and block-axis properties.
fn resolve_size_kw(k: &SpecSize, ctx: &Ctx) -> SizeKeyword {
    match k {
        SpecSize::MinContent => SizeKeyword::MinContent,
        SpecSize::MaxContent => SizeKeyword::MaxContent,
        SpecSize::FitContent => SizeKeyword::FitContent,
        SpecSize::FitContentLp(lp) => SizeKeyword::FitContentLp(resolve_lp(lp, ctx)),
        SpecSize::Stretch => SizeKeyword::Stretch,
        SpecSize::StretchLp(lp) => SizeKeyword::StretchLp(resolve_lp(lp, ctx)),
    }
}

/// `l` as a `calc()` linear combination of its specified units.
fn length_lin(l: Length) -> Lin {
    let f = |v: f32| f64::from(v);
    match l {
        Length::Px(v) => Lin {
            px: f(v),
            ..Lin::default()
        },
        Length::Em(v) => Lin {
            em: f(v),
            ..Lin::default()
        },
        Length::Rem(v) => Lin {
            rem: f(v),
            ..Lin::default()
        },
        Length::Ch(v) => Lin {
            ch: f(v),
            ..Lin::default()
        },
        Length::Ex(v) => Lin {
            ex: f(v),
            ..Lin::default()
        },
        Length::Lh(v) => Lin {
            lh: f(v),
            ..Lin::default()
        },
        Length::Rlh(v) => Lin {
            rlh: f(v),
            ..Lin::default()
        },
        Length::Vw(v) => Lin {
            vw: f(v),
            ..Lin::default()
        },
        Length::Vh(v) => Lin {
            vh: f(v),
            ..Lin::default()
        },
        Length::Vmin(v) => Lin {
            vmin: f(v),
            ..Lin::default()
        },
        Length::Vmax(v) => Lin {
            vmax: f(v),
            ..Lin::default()
        },
        Length::Cqw(v) => Lin {
            cqw: f(v),
            ..Lin::default()
        },
        Length::Cqh(v) => Lin {
            cqh: f(v),
            ..Lin::default()
        },
        Length::Cqi(v) => Lin {
            cqi: f(v),
            ..Lin::default()
        },
        Length::Cqb(v) => Lin {
            cqb: f(v),
            ..Lin::default()
        },
        Length::Cqmin(v) => Lin {
            cqmin: f(v),
            ..Lin::default()
        },
        Length::Cqmax(v) => Lin {
            cqmax: f(v),
            ..Lin::default()
        },
    }
}

fn percent_lin(p: f32) -> Lin {
    let p = f64::from(p);
    Lin {
        pct: p,
        pct_seen: p.abs().max(f64::MIN_POSITIVE),
        ..Lin::default()
    }
}

/// A specified `<length-percentage>` as a plain linear combination for substituting the
/// `size` keyword of a `calc-size()`: `None` when it is bounded or has a `round()`-like term.
fn lp_lin(lp: &Lp) -> Option<Lin> {
    match lp {
        Lp::Len(l) => Some(length_lin(*l)),
        Lp::Percent(p) => Some(percent_lin(*p)),
        Lp::Calc(c) if c.is_plain() && !c.has_size() => Some(c.value),
        Lp::Calc(_) => None,
    }
}

/// A computed `<length-percentage>` as a plain linear combination (for a nested `calc-size()`
/// basis that simplified to one).
fn computed_lp_lin(v: &LengthPercentage) -> Option<Lin> {
    match *v {
        LengthPercentage::Px(p) => Some(Lin {
            px: f64::from(p),
            ..Lin::default()
        }),
        LengthPercentage::Percent(p) => Some(percent_lin(p)),
        // Bounds are strict here: only a plain linear combination substitutes.
        LengthPercentage::Calc(ref c) if c.is_linear() => Some(Lin {
            px: f64::from(c.value.px),
            pct: f64::from(c.value.percent),
            pct_seen: f64::from(c.value.percent).abs(),
            ..Lin::default()
        }),
        LengthPercentage::Calc(_) => None,
    }
}

/// A computed `<length-percentage>` as a `LengthPercentageAuto`.
fn length_to_lpa(v: LengthPercentage) -> LengthPercentageAuto {
    match v {
        LengthPercentage::Px(p) => LengthPercentageAuto::Px(p),
        LengthPercentage::Percent(p) => LengthPercentageAuto::Percent(p),
        LengthPercentage::Calc(c) => LengthPercentageAuto::Calc(c),
    }
}

/// A computed `<length-percentage>` value for a `calc-size()` that simplified.
fn scalc_lpa(c: &SCalc, ctx: &Ctx) -> LengthPercentageAuto {
    match resolve_calc(c, ctx) {
        Resolved::Px(p) => LengthPercentageAuto::Px(p),
        Resolved::Percent(p) => LengthPercentageAuto::Percent(p),
        Resolved::Calc(c) => LengthPercentageAuto::calc(c),
    }
}

/// Resolves the units (`em`, `vw`, ...) of a `calc-size()` calculation to px; `size`, percentages
/// and percentages-seen stay for layout.
fn resolve_units_scalc(c: &SCalc, ctx: &Ctx) -> SCalc {
    let lin = |l: &Lin| -> Lin {
        let v = linear(l, ctx);
        Lin {
            px: f64::from(v.px),
            pct: f64::from(v.percent),
            sz: l.sz,
            anchor: l.anchor,
            pct_seen: l.pct_seen,
            ..Lin::default()
        }
    };
    SCalc {
        value: lin(&c.value),
        lo: c.lo.iter().map(lin).collect(),
        hi: c.hi.iter().map(lin).collect(),
        nl: c.nl.as_ref().map(|n| {
            Box::new(SNl {
                op: n.op,
                k: n.k,
                a: lin(&n.a),
                b: lin(&n.b),
            })
        }),
        hypot: c.hypot.as_ref().map(|h| {
            Box::new(SHypot {
                k: h.k,
                args: h.args.iter().map(lin).collect(),
            })
        }),
        term: c.term.as_ref().map(|t| {
            Box::new(crate::calc::STerm {
                op: t.op,
                k: t.k,
                args: t.args.iter().map(|a| resolve_units_scalc(a, ctx)).collect(),
            })
        }),
        anchors: c.anchors.clone(),
        pct_only: c.pct_only,
    }
}

/// A `calc-size()` whose calculation and basis have resolved units: simplifies to a keyword or
/// a `<length-percentage>` when possible, else a [`SizeKeyword::CalcSize`].
fn resolve_calc_size_value(
    spec: &SpecCalcSize,
    basis: CalcSizeBasis,
    ctx: &Ctx,
) -> (LengthPercentageAuto, SizeKeyword) {
    if spec.calc.is_size_only() {
        return match basis {
            CalcSizeBasis::Auto => (LengthPercentageAuto::Auto, SizeKeyword::None),
            CalcSizeBasis::MinContent => (LengthPercentageAuto::Auto, SizeKeyword::MinContent),
            CalcSizeBasis::MaxContent => (LengthPercentageAuto::Auto, SizeKeyword::MaxContent),
            CalcSizeBasis::FitContent => (LengthPercentageAuto::Auto, SizeKeyword::FitContent),
            CalcSizeBasis::Stretch => (LengthPercentageAuto::Auto, SizeKeyword::Stretch),
            // `calc-size(any, size)` is rejected at parse time and no transition produces
            // it: keep it as a `calc-size()` (it resolves with a zero basis).
            CalcSizeBasis::Any => (
                LengthPercentageAuto::Auto,
                SizeKeyword::CalcSize(Arc::new(CalcSize {
                    basis: CalcSizeBasis::Any,
                    calc: spec.calc.clone(),
                })),
            ),
            CalcSizeBasis::Length(l) => (length_to_lpa(l), SizeKeyword::None),
            CalcSizeBasis::CalcSize(inner) => {
                (LengthPercentageAuto::Auto, SizeKeyword::CalcSize(inner))
            }
        };
    }
    let calc = resolve_units_scalc(&spec.calc, ctx);
    (
        LengthPercentageAuto::Auto,
        SizeKeyword::CalcSize(Arc::new(CalcSize { basis, calc })),
    )
}

/// A `calc-size()` with a keyword basis: resolves to a keyword or a `calc-size()` value.
fn resolve_calc_size_kw(
    spec: &SpecCalcSize,
    basis: CalcSizeBasis,
    ctx: &Ctx,
) -> (LengthPercentageAuto, SizeKeyword) {
    resolve_calc_size_value(spec, basis, ctx)
}

/// A resolved `<length-percentage> | auto` as a computed `flex-basis`.
fn flex_basis_of(v: LengthPercentageAuto) -> FlexBasis {
    match v {
        LengthPercentageAuto::Auto
        | LengthPercentageAuto::Anchor(_)
        | LengthPercentageAuto::AnchorSize(_) => FlexBasis::Auto,
        LengthPercentageAuto::Px(px) => FlexBasis::Size(LengthPercentage::Px(px)),
        LengthPercentageAuto::Percent(p) => FlexBasis::Size(LengthPercentage::Percent(p)),
        LengthPercentageAuto::Calc(c) => FlexBasis::Size(LengthPercentage::Calc(c)),
    }
}

/// Resolves a specified `calc-size()` (CSS Values 5 §10.5) to its computed value: a plain
/// length-percentage or keyword when it simplifies, else `SizeKeyword::CalcSize`.
fn resolve_calc_size(spec: &SpecCalcSize, ctx: &Ctx) -> (LengthPercentageAuto, SizeKeyword) {
    if !spec.calc.has_size() {
        return (scalc_lpa(&spec.calc, ctx), SizeKeyword::None);
    }
    match &spec.basis {
        SpecCalcSizeBasis::Length(lp) => {
            if let Some(b) = lp_lin(lp)
                && let Some(c) = crate::calc::substitute_size(&spec.calc, &b)
            {
                return (scalc_lpa(&c, ctx), SizeKeyword::None);
            }
            let length = resolve_lp(lp, ctx);
            resolve_calc_size_value(spec, CalcSizeBasis::Length(length), ctx)
        }
        SpecCalcSizeBasis::CalcSize(inner) => {
            let (lpa, kw) = resolve_calc_size(inner, ctx);
            if kw != SizeKeyword::None {
                let basis = match kw {
                    SizeKeyword::MinContent => CalcSizeBasis::MinContent,
                    SizeKeyword::MaxContent => CalcSizeBasis::MaxContent,
                    SizeKeyword::FitContent => CalcSizeBasis::FitContent,
                    SizeKeyword::Stretch => CalcSizeBasis::Stretch,
                    SizeKeyword::CalcSize(inner) => CalcSizeBasis::CalcSize(inner),
                    _ => CalcSizeBasis::Auto,
                };
                return resolve_calc_size_kw(spec, basis, ctx);
            }
            let basis = match lpa {
                LengthPercentageAuto::Auto => CalcSizeBasis::Auto,
                LengthPercentageAuto::Px(p) => CalcSizeBasis::Length(LengthPercentage::Px(p)),
                LengthPercentageAuto::Percent(p) => {
                    CalcSizeBasis::Length(LengthPercentage::Percent(p))
                }
                LengthPercentageAuto::Calc(c) => CalcSizeBasis::Length(LengthPercentage::Calc(c)),
                LengthPercentageAuto::Anchor(_) | LengthPercentageAuto::AnchorSize(_) => {
                    CalcSizeBasis::Auto
                }
            };
            if let CalcSizeBasis::Length(ref l) = basis
                && let Some(b) = computed_lp_lin(l)
                && let Some(c) = crate::calc::substitute_size(&spec.calc, &b)
            {
                return (scalc_lpa(&c, ctx), SizeKeyword::None);
            }
            resolve_calc_size_value(spec, basis, ctx)
        }
        SpecCalcSizeBasis::Auto => resolve_calc_size_kw(spec, CalcSizeBasis::Auto, ctx),
        SpecCalcSizeBasis::MinContent => resolve_calc_size_kw(spec, CalcSizeBasis::MinContent, ctx),
        SpecCalcSizeBasis::MaxContent => resolve_calc_size_kw(spec, CalcSizeBasis::MaxContent, ctx),
        SpecCalcSizeBasis::FitContent => resolve_calc_size_kw(spec, CalcSizeBasis::FitContent, ctx),
        SpecCalcSizeBasis::Stretch => resolve_calc_size_kw(spec, CalcSizeBasis::Stretch, ctx),
        SpecCalcSizeBasis::Any => {
            let calc = resolve_units_scalc(&spec.calc, ctx);
            (
                LengthPercentageAuto::Auto,
                SizeKeyword::CalcSize(Arc::new(CalcSize {
                    basis: CalcSizeBasis::Any,
                    calc,
                })),
            )
        }
    }
}

/// A resolved `<length-percentage>` fallback of `anchor()` as a computed inset value.
fn lpa_from_lp(v: LengthPercentage) -> LengthPercentageAuto {
    match v {
        LengthPercentage::Px(px) => LengthPercentageAuto::Px(px),
        LengthPercentage::Percent(p) => LengthPercentageAuto::Percent(p),
        LengthPercentage::Calc(c) => LengthPercentageAuto::Calc(c),
    }
}

/// A specified anchor-function fallback as a computed value: its units are resolved now,
/// nested anchor functions stay for layout, and the function is resolved by layout later.
fn resolve_anchor_fallback(v: &crate::properties::AnchorValue, ctx: &Ctx) -> LengthPercentageAuto {
    match v {
        crate::properties::AnchorValue::Lp(l) => lpa_from_lp(resolve_lp(l, ctx)),
        crate::properties::AnchorValue::Anchor(a) => {
            LengthPercentageAuto::anchor(resolve_anchor_function(a, ctx))
        }
        crate::properties::AnchorValue::AnchorSize(a) => resolve_anchor_size(a, ctx),
    }
}

/// A specified `anchor()` as a computed value.
fn resolve_anchor_function(a: &crate::properties::AnchorSpec, ctx: &Ctx) -> crate::AnchorFunction {
    crate::AnchorFunction {
        name: a.name.clone(),
        side: a.side,
        fallback: a.fallback.as_ref().map(|f| resolve_anchor_fallback(f, ctx)),
    }
}

/// A specified `anchor-size()` as a computed value: its fallback is computed like any
/// length-percentage (or nested anchor function), and the function is resolved by layout
/// (CSS Anchor Positioning 1 §5.1).
fn resolve_anchor_size_fn(
    a: &crate::properties::AnchorSizeSpec,
    ctx: &Ctx,
) -> crate::AnchorSizeFunction {
    crate::AnchorSizeFunction {
        name: a.name.clone(),
        size: a.size,
        fallback: a.fallback.as_ref().map(|f| resolve_anchor_fallback(f, ctx)),
    }
}

/// A specified `anchor-size()` as a computed inset or size value.
fn resolve_anchor_size(a: &crate::properties::AnchorSizeSpec, ctx: &Ctx) -> LengthPercentageAuto {
    LengthPercentageAuto::anchor_size(resolve_anchor_size_fn(a, ctx))
}

fn resolve_lpa(v: &Lpa, ctx: &Ctx) -> LengthPercentageAuto {
    match v {
        Lpa::Len(l) => LengthPercentageAuto::Px(clamp_length(l.resolve(ctx))),
        Lpa::Percent(p) => LengthPercentageAuto::Percent(clamp_length(*p)),
        Lpa::Calc(c) => match resolve_calc(c, ctx) {
            Resolved::Px(p) => LengthPercentageAuto::Px(p),
            Resolved::Percent(p) => LengthPercentageAuto::Percent(p),
            Resolved::Calc(c) => LengthPercentageAuto::calc(c),
        },
        Lpa::Auto => LengthPercentageAuto::Auto,
    }
}

/// `scroll-margin`: lengths only, so the computed value is px (clamped to `±MAX_LENGTH`).
fn resolve_scroll_margin(v: &Lp, ctx: &Ctx) -> f32 {
    match resolve_lp(v, ctx) {
        LengthPercentage::Px(px) => px,
        LengthPercentage::Percent(_) => 0.0,
        LengthPercentage::Calc(c) => c.resolve(0.0),
    }
}

/// `scroll-padding`: not negative, so a negative length or percentage becomes 0 (`auto` stays
/// `auto`, and a `calc()` that may become negative is clamped when it is resolved).
fn resolve_scroll_padding(v: &Lpa, ctx: &Ctx) -> LengthPercentageAuto {
    match resolve_lpa(v, ctx) {
        LengthPercentageAuto::Px(px) => LengthPercentageAuto::Px(px.max(0.0)),
        LengthPercentageAuto::Percent(p) => LengthPercentageAuto::Percent(p.max(0.0)),
        v => v,
    }
}

/// A border width: lengths only (the parser rejects percentages).
fn resolve_border_width(v: &Lp, ctx: &Ctx) -> f32 {
    match v {
        Lp::Len(l) => l.resolve(ctx),
        Lp::Percent(_) => MEDIUM_BORDER_WIDTH,
        Lp::Calc(c) => calc_px(c, ctx, 0.0),
    }
}

/// A `column-rule-width` / `row-rule-width` list (CSS Gaps 1 §4.3): the lengths resolve to
/// px, clamp at zero and snap as border widths.
fn gap_rule_width(a: Act<'_>, parent: &crate::GapList<f32>, ctx: &Ctx) -> crate::GapList<f32> {
    let initial = || crate::GapList::single(crate::snap_line_width(MEDIUM_BORDER_WIDTH, ctx.dpr));
    match a {
        Act::Inherit => parent.clone(),
        Act::Value(Value::GapRuleWidth(list)) => list
            .compute(ctx, |lp| {
                crate::snap_line_width(clamp_non_negative(resolve_border_width(lp, ctx)), ctx.dpr)
            })
            .unwrap_or_else(initial),
        Act::Initial | Act::Value(_) => initial(),
    }
}

/// A `column-rule-style` / `row-rule-style` list (CSS Gaps 1 §4.2).
fn gap_rule_style(
    a: Act<'_>,
    parent: &crate::GapList<BorderStyle>,
    ctx: &Ctx,
) -> crate::GapList<BorderStyle> {
    match a {
        Act::Inherit => parent.clone(),
        Act::Value(Value::GapRuleStyle(list)) => list
            .compute(ctx, |s| *s)
            .unwrap_or_else(|| crate::GapList::single(BorderStyle::None)),
        Act::Initial | Act::Value(_) => crate::GapList::single(BorderStyle::None),
    }
}

/// A `column-rule-color` / `row-rule-color` list (CSS Gaps 1 §4.1), `currentcolor` resolved
/// against the element's `color` (and `light-dark()` against the used colour scheme).
fn gap_rule_color(
    a: Act<'_>,
    parent: &crate::GapList<Color>,
    current: Color,
    dark: bool,
    ctx: &Ctx,
) -> crate::GapList<Color> {
    let initial = || crate::GapList::single(current);
    match a {
        Act::Inherit => parent.clone(),
        Act::Value(Value::GapRuleColor(list)) => list
            .compute(ctx, |c| c.resolve(current, dark))
            .unwrap_or_else(initial),
        Act::Initial | Act::Value(_) => initial(),
    }
}

/// For properties whose grammar excludes percentages, even in math.
fn resolve_pure_length(v: &Lp, ctx: &Ctx) -> f32 {
    match v {
        Lp::Len(l) => l.resolve(ctx),
        Lp::Percent(_) => 0.0,
        Lp::Calc(c) => calc_px(c, ctx, 0.0),
    }
}

/// `-webkit-text-stroke-width`: a non-negative length in px, clamped to the painted cap.
fn resolve_text_stroke_width(v: &Lp, ctx: &Ctx) -> f32 {
    let px = resolve_pure_length(v, ctx);
    clamp_to(px, 0.0, crate::MAX_TEXT_STROKE_WIDTH)
}

/// A computed `contain-intrinsic-width` / `-height`: not inherited; a `calc()` below zero is 0.
fn contain_intrinsic(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    p: Prop,
    inherited: crate::ContainIntrinsic,
    ctx: &Ctx,
) -> crate::ContainIntrinsic {
    match act(cascaded, p) {
        Act::Inherit => inherited,
        Act::Value(Value::ContainIntrinsic(auto, len)) => crate::ContainIntrinsic {
            auto: *auto,
            length: len
                .as_ref()
                .map(|l| clamp_non_negative(resolve_border_width(l, ctx))),
        },
        _ => crate::ContainIntrinsic::default(),
    }
}

fn bolder(w: u16) -> u16 {
    match w {
        0..=349 => 400,
        350..=549 => 700,
        _ => 900,
    }
}

fn lighter(w: u16) -> u16 {
    match w {
        0..=549 => 100,
        550..=749 => 400,
        _ => 700,
    }
}

/// A specified `font-size` in px, before clamping, given the parent's and the element's and
/// its parent's `math-depth`.
/// Recomputes `font-size: math` after an animated `math-depth` is applied (CSS Transitions,
/// CSS Animations): the cascade computed the size from the non-animated depth.
#[allow(clippy::too_many_arguments)]
fn recompute_math_font_size(
    style: &mut ComputedStyle,
    extra: &Extra,
    cascaded: &Cascaded,
    parent: &ComputedStyle,
    rem: f32,
    rlh: f32,
    vp: Viewport,
    cq: crate::container::CqUnits,
    fonts: &dyn crate::FontMetricsSource,
) {
    if !matches!(
        act(cascaded, Prop::FontSize),
        Act::Value(Value::FontSize(FontSizeValue::Math))
    ) {
        return;
    }
    let parent_ctx = Ctx::with_ratios(parent.font_size, rem, vp, unit_ratios(fonts, parent))
        .with_cq(cq)
        .with_lh(line_height_px(fonts, parent))
        .with_rlh(rlh);
    let fs = font_size_value(
        &FontSizeValue::Math,
        parent,
        &parent_ctx,
        fonts,
        style.math_depth,
    );
    let fs = monospace_size(
        fs,
        extra.font_basis,
        is_monospace(parent),
        is_monospace(style),
    );
    style.font_size = clamp_font_size(fs);
}

fn font_size_value(
    v: &FontSizeValue,
    parent: &ComputedStyle,
    parent_ctx: &Ctx,
    fonts: &dyn crate::FontMetricsSource,
    depth: i32,
) -> f32 {
    let parent_size = parent.font_size;
    match v {
        FontSizeValue::Length(l) => l.resolve(parent_ctx),
        FontSizeValue::Calc(c) => calc_px(c, parent_ctx, parent_size),
        FontSizeValue::Percent(p) => p / 100.0 * parent_size,
        FontSizeValue::Absolute(px) => *px,
        FontSizeValue::Smaller => parent_size / 1.2,
        FontSizeValue::Larger => parent_size * 1.2,
        FontSizeValue::Math => math_font_size(
            parent_size,
            parent.math_depth,
            depth,
            fonts.math_script_percentages(parent),
        ),
    }
}

/// Where a font size comes from, for the size of `monospace` (see [`monospace_size`]).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
enum FontBasis {
    /// A keyword, with its size in px for other families.
    Keyword(f32),
    /// Relative to one that is not absolute.
    Relative,
    /// A length of its own.
    #[default]
    Absolute,
}

/// Whether `font-family` is the keyword `monospace` alone.
fn is_monospace(s: &ComputedStyle) -> bool {
    s.font_family == crate::GenericFamily::Monospace
        && s.font_family_list.as_deref() == Some("monospace")
}

/// Text in `monospace` alone is 13px where other text is 16px, as in other browsers (`pre` and
/// `code` rely on it), unless the size was given as a length. `fs` is the size worked out from
/// the parent's, which is in `monospace` if `parent_mono`.
fn monospace_size(fs: f32, basis: FontBasis, parent_mono: bool, mono: bool) -> f32 {
    match basis {
        FontBasis::Absolute => fs,
        FontBasis::Keyword(px) if mono => match px as i32 {
            13 => 12.0,
            16 => 13.0,
            18 => 16.0,
            24 => 20.0,
            32 => 26.0,
            48 => 39.0,
            _ => px,
        },
        FontBasis::Keyword(px) => px,
        FontBasis::Relative if mono == parent_mono => fs,
        FontBasis::Relative if mono => fs * 13.0 / 16.0,
        FontBasis::Relative => fs * 16.0 / 13.0,
    }
}

/// The computed integer of a specified `math-depth` (MathML Core §4.5), given the inherited
/// (parent's) depth and `math-style`. `auto-add` adds one when the inherited `math-style`
/// is `compact`, saturating at the `i32` bounds.
fn math_depth_value(v: &MathDepthValue, inherited: i32, inherited_style: crate::MathStyle) -> i32 {
    match v {
        MathDepthValue::AutoAdd => match inherited_style {
            crate::MathStyle::Compact => inherited.saturating_add(1),
            crate::MathStyle::Normal => inherited,
        },
        MathDepthValue::Add(n) => inherited.saturating_add(*n),
        MathDepthValue::Absolute(n) => *n,
    }
}

/// MATH script percentages are both relative to depth zero. Use their
/// ratio for 1 -> 2, its reciprocal for 2 -> 1, and 0.71 outside that
/// interval. Bound work independently of the size of the specified integers.
fn math_font_size(
    parent_size: f32,
    parent_depth: i32,
    depth: i32,
    percentages: Option<(u8, u8)>,
) -> f32 {
    const FACTOR: f32 = 0.71;
    const MAX_STEPS: u64 = 512;
    let diff = i64::from(depth) - i64::from(parent_depth);
    if diff == 0 || parent_size == 0.0 {
        return parent_size;
    }
    let steps = diff.unsigned_abs();
    if steps > MAX_STEPS {
        return if diff > 0 { 0.0 } else { f32::INFINITY };
    }
    let scale = if let Some((a @ 1..=100, b @ 1..=100)) = percentages {
        let factor = |level: i32| match level {
            0 => 1.0,
            1 => f32::from(a) / 100.,
            _ => f32::from(b) / 100.,
        };
        let lo = parent_depth.min(depth).clamp(0, 2);
        let hi = parent_depth.max(depth).clamp(0, 2);
        FACTOR.powi(steps as i32 - (hi - lo)) * (factor(hi) / factor(lo))
    } else {
        FACTOR.powi(steps as i32)
    };
    if diff > 0 {
        parent_size * scale
    } else if scale == 0.0 {
        f32::INFINITY
    } else {
        parent_size / scale
    }
}

/// The line height of `s` in px for the `lh` unit; 0 while nothing uses the unit.
fn line_height_px(fonts: &dyn crate::FontMetricsSource, s: &ComputedStyle) -> f32 {
    match s.line_height {
        LineHeight::Px(v) => v,
        LineHeight::Normal if crate::values::line_units() => fonts.normal_line_height(s),
        LineHeight::Normal => 0.0,
    }
}

/// The root element's line height for `rlh`, measured even before `lh`/`rlh` is seen: a style
/// attribute can introduce the unit after the root was styled, and the value is kept for later
/// restyles.
fn root_line_height(fonts: &dyn crate::FontMetricsSource, s: &ComputedStyle) -> f32 {
    match s.line_height {
        LineHeight::Px(v) => v,
        LineHeight::Normal => fonts.normal_line_height(s),
    }
}

/// `ch` and `ex` of the first available face of `style`'s `font-family`: what `fonts` measures
/// (web fonts), else the bundled-face constants of [`crate::font_unit_ratios`].
fn unit_ratios(
    fonts: &dyn crate::FontMetricsSource,
    style: &ComputedStyle,
) -> crate::FontUnitRatios {
    fonts
        .unit_ratios(style)
        .unwrap_or_else(|| crate::font_unit_ratios(style.font_family, style.font_weight))
}

/// What the custom properties of an element resolve against: the parent's, the
/// registrations, the style of the parent and the root font size and viewport.
struct VarEnv<'a> {
    samples: Option<&'a crate::transition::VariableSamples>,
    /// The computed custom properties of the parent.
    vars: &'a VarMap,
    reg: &'a Registry,
    parent: &'a ComputedStyle,
    rem: f32,
    rlh: f32,
    /// Whether this is the root element's own cascade (its `font-size` and `line-height`
    /// resolve `rlh` against the initial values, CSS Values 4 §6.1.2).
    root: bool,
    vp: Viewport,
    cq: crate::container::CqUnits,
    fonts: &'a dyn crate::FontMetricsSource,
    /// The environment variables of `env()`.
    env: Environment,
    /// The document and element `attr()` reads attributes from.
    doc: &'a Document,
    el: lode_dom::NodeId,
    /// The sibling positions of this style pass (`sibling-index()` / `sibling-count()`).
    sibling_index: &'a SiblingIndex,
}

/// The properties a `@position-try` rule may set (CSS Anchor Positioning 1 §6.4): the inset,
/// margin and sizing properties, the self-alignment properties, `position-anchor` and
/// `position-area`. Every other declaration in the rule is invalid and ignored.
fn position_try_allows(p: Prop) -> bool {
    matches!(
        p,
        Prop::Top
            | Prop::Right
            | Prop::Bottom
            | Prop::Left
            | Prop::MarginTop
            | Prop::MarginRight
            | Prop::MarginBottom
            | Prop::MarginLeft
            | Prop::Width
            | Prop::Height
            | Prop::MinWidth
            | Prop::MaxWidth
            | Prop::MinHeight
            | Prop::MaxHeight
            | Prop::AlignSelf
            | Prop::JustifySelf
            | Prop::PositionAnchor
            | Prop::PositionArea
    )
}

/// Applies the try tactics of one `position-try-fallbacks` item to the computed style `s`
/// (CSS Anchor Positioning 1 §6.1): flips the block or inline axis in the box's writing mode,
/// swapping the two opposite inset and margin properties and mirroring `anchor()` sides,
/// `position-area`, and `align-self` / `justify-self`.
fn apply_try_tactic(s: &mut ComputedStyle, t: PositionTryTactic) {
    use crate::AnchorSide;
    use crate::PositionArea as P;
    use crate::PositionAreaAxis as A;
    if t.is_none() {
        return;
    }
    let wm_vertical = s.writing_mode.is_vertical();
    let (flip_block, flip_inline) = (t.flips_block(), t.flips_inline());
    // Physical axes: in horizontal-tb the block axis is vertical; in vertical modes it is
    // horizontal.
    let flip_vertical = if wm_vertical { flip_inline } else { flip_block };
    let flip_horizontal = if wm_vertical { flip_block } else { flip_inline };
    let flip_side = |side: &mut AnchorSide, vertical: bool, flipped: bool| {
        if !flipped {
            return;
        }
        let side_kind = |s: &mut AnchorSide, a: AnchorSide, b: AnchorSide| {
            if *s == a {
                *s = b;
            } else if *s == b {
                *s = a;
            }
        };
        if vertical {
            side_kind(side, AnchorSide::Top, AnchorSide::Bottom);
        } else {
            side_kind(side, AnchorSide::Left, AnchorSide::Right);
        }
        // Flipping either axis mirrors the logical start/end sides of that axis.
        side_kind(side, AnchorSide::Start, AnchorSide::End);
        side_kind(side, AnchorSide::SelfStart, AnchorSide::SelfEnd);
        if let AnchorSide::Percent(p) = side {
            *p = 100.0 - *p;
        }
    };
    let flip_value = |v: &mut LengthPercentageAuto, vertical: bool, flipped: bool| {
        if !flipped {
            return;
        }
        if let LengthPercentageAuto::Anchor(a) = v {
            let mut a = (**a).clone();
            flip_side(&mut a.side, vertical, flipped);
            *v = LengthPercentageAuto::Anchor(Arc::new(a));
        }
    };
    if flip_vertical {
        std::mem::swap(&mut s.inset.top, &mut s.inset.bottom);
        flip_value(&mut s.inset.top, true, flip_vertical);
        flip_value(&mut s.inset.bottom, true, flip_vertical);
        std::mem::swap(&mut s.margin.top, &mut s.margin.bottom);
        flip_value(&mut s.margin.top, true, flip_vertical);
        flip_value(&mut s.margin.bottom, true, flip_vertical);
    }
    if flip_horizontal {
        std::mem::swap(&mut s.inset.left, &mut s.inset.right);
        flip_value(&mut s.inset.left, false, flip_horizontal);
        flip_value(&mut s.inset.right, false, flip_horizontal);
        std::mem::swap(&mut s.margin.left, &mut s.margin.right);
        flip_value(&mut s.margin.left, false, flip_horizontal);
        flip_value(&mut s.margin.right, false, flip_horizontal);
    }
    let toggle = |a: A, flipped: bool| -> A {
        if !flipped {
            return a;
        }
        match a {
            A::Start => A::End,
            A::End => A::Start,
            A::SpanStart => A::SpanEnd,
            A::SpanEnd => A::SpanStart,
            A::Left => A::Right,
            A::Right => A::Left,
            A::SpanLeft => A::SpanRight,
            A::SpanRight => A::SpanLeft,
            A::XStart => A::XEnd,
            A::XEnd => A::XStart,
            A::SpanXStart => A::SpanXEnd,
            A::SpanXEnd => A::SpanXStart,
            A::SelfXStart => A::SelfXEnd,
            A::SelfXEnd => A::SelfXStart,
            A::SpanSelfXStart => A::SpanSelfXEnd,
            A::SpanSelfXEnd => A::SpanSelfXStart,
            A::Top => A::Bottom,
            A::Bottom => A::Top,
            A::SpanTop => A::SpanBottom,
            A::SpanBottom => A::SpanTop,
            A::YStart => A::YEnd,
            A::YEnd => A::YStart,
            A::SpanYStart => A::SpanYEnd,
            A::SpanYEnd => A::SpanYStart,
            A::SelfYStart => A::SelfYEnd,
            A::SelfYEnd => A::SelfYStart,
            A::SpanSelfYStart => A::SpanSelfYEnd,
            A::SpanSelfYEnd => A::SpanSelfYStart,
            A::Center | A::SpanAll => a,
        }
    };
    s.position_area = match s.position_area.clone() {
        P::None => P::None,
        P::Physical {
            horizontal,
            vertical,
        } => P::Physical {
            horizontal: toggle(horizontal, flip_horizontal),
            vertical: toggle(vertical, flip_vertical),
        },
        P::Logical { block, inline } => P::Logical {
            block: toggle(block, flip_block),
            inline: toggle(inline, flip_inline),
        },
        P::SelfLogical { block, inline } => P::SelfLogical {
            block: toggle(block, flip_block),
            inline: toggle(inline, flip_inline),
        },
    };
    let flip_align = |a: &mut Option<AlignItems>, flipped: bool| {
        if !flipped {
            return;
        }
        if let Some(v) = a {
            *v = match *v {
                AlignItems::Start => AlignItems::End,
                AlignItems::End => AlignItems::Start,
                AlignItems::FlexStart => AlignItems::FlexEnd,
                AlignItems::FlexEnd => AlignItems::FlexStart,
                AlignItems::FlowStart => AlignItems::FlowEnd,
                AlignItems::FlowEnd => AlignItems::FlowStart,
                AlignItems::SelfStart => AlignItems::SelfEnd,
                AlignItems::SelfEnd => AlignItems::SelfStart,
                AlignItems::Left => AlignItems::Right,
                AlignItems::Right => AlignItems::Left,
                other => other,
            };
        }
    };
    flip_align(&mut s.align_self, flip_block);
    flip_align(&mut s.justify_self, flip_inline);
    if t.flip_start {
        apply_flip_start(s);
    }
}

/// `flip-start` (CSS Anchor Positioning 1 §4.1): swaps the start sides diagonally, block-start
/// with inline-start and block-end with inline-end. In `horizontal-tb` and `vertical-lr` that is
/// top↔left and bottom↔right; in `vertical-rl` (block-start is right) top↔right and
/// bottom↔left. Applies to the insets, the margins, `anchor()` sides, `position-area` and
/// the self-alignment. Deviation: `direction` is not taken into account (like the other tactics).
fn apply_flip_start(s: &mut ComputedStyle) {
    use crate::AnchorSide;
    use crate::PositionArea as P;
    use crate::PositionAreaAxis as A;
    let rl = s.writing_mode == crate::WritingMode::VerticalRl;
    let side = |a: &mut AnchorSide| {
        *a = match *a {
            AnchorSide::Top if rl => AnchorSide::Right,
            AnchorSide::Top => AnchorSide::Left,
            AnchorSide::Left if rl => AnchorSide::Bottom,
            AnchorSide::Left => AnchorSide::Top,
            AnchorSide::Bottom if rl => AnchorSide::Left,
            AnchorSide::Bottom => AnchorSide::Right,
            AnchorSide::Right if rl => AnchorSide::Top,
            AnchorSide::Right => AnchorSide::Bottom,
            other => other,
        };
    };
    let value = |v: &mut LengthPercentageAuto| {
        if let LengthPercentageAuto::Anchor(a) = v {
            let mut a = (**a).clone();
            side(&mut a.side);
            *v = LengthPercentageAuto::Anchor(Arc::new(a));
        }
    };
    // Old physical sides: (top, right, bottom, left) -> the side each moves to.
    let (top, right, bottom, left) = if rl {
        // top↔right, bottom↔left
        (
            s.inset.right.clone(),
            s.inset.top.clone(),
            s.inset.left.clone(),
            s.inset.bottom.clone(),
        )
    } else {
        // top↔left, bottom↔right
        (
            s.inset.left.clone(),
            s.inset.bottom.clone(),
            s.inset.right.clone(),
            s.inset.top.clone(),
        )
    };
    s.inset.top = top;
    s.inset.right = right;
    s.inset.bottom = bottom;
    s.inset.left = left;
    let (mtop, mright, mbottom, mleft) = if rl {
        (
            s.margin.right.clone(),
            s.margin.top.clone(),
            s.margin.left.clone(),
            s.margin.bottom.clone(),
        )
    } else {
        (
            s.margin.left.clone(),
            s.margin.bottom.clone(),
            s.margin.right.clone(),
            s.margin.top.clone(),
        )
    };
    s.margin.top = mtop;
    s.margin.right = mright;
    s.margin.bottom = mbottom;
    s.margin.left = mleft;
    value(&mut s.inset.top);
    value(&mut s.inset.right);
    value(&mut s.inset.bottom);
    value(&mut s.inset.left);
    value(&mut s.margin.top);
    value(&mut s.margin.right);
    value(&mut s.margin.bottom);
    value(&mut s.margin.left);
    let transpose = |a: A| -> A {
        match a {
            A::Left if rl => A::Bottom,
            A::Left => A::Top,
            A::Right if rl => A::Top,
            A::Right => A::Bottom,
            A::Top if rl => A::Right,
            A::Top => A::Left,
            A::Bottom if rl => A::Left,
            A::Bottom => A::Right,
            A::SpanLeft if rl => A::SpanBottom,
            A::SpanLeft => A::SpanTop,
            A::SpanRight if rl => A::SpanTop,
            A::SpanRight => A::SpanBottom,
            A::SpanTop if rl => A::SpanRight,
            A::SpanTop => A::SpanLeft,
            A::SpanBottom if rl => A::SpanLeft,
            A::SpanBottom => A::SpanRight,
            A::XStart => A::YStart,
            A::XEnd => A::YEnd,
            A::SpanXStart => A::SpanYStart,
            A::SpanXEnd => A::SpanYEnd,
            A::SelfXStart => A::SelfYStart,
            A::SelfXEnd => A::SelfYEnd,
            A::SpanSelfXStart => A::SpanSelfYStart,
            A::SpanSelfXEnd => A::SpanSelfYEnd,
            A::YStart => A::XStart,
            A::YEnd => A::XEnd,
            A::SpanYStart => A::SpanXStart,
            A::SpanYEnd => A::SpanXEnd,
            A::SelfYStart => A::SelfXStart,
            A::SelfYEnd => A::SelfXEnd,
            A::SpanSelfYStart => A::SpanSelfXStart,
            A::SpanSelfYEnd => A::SpanSelfXEnd,
            other => other,
        }
    };
    s.position_area = match s.position_area.clone() {
        P::None => P::None,
        P::Physical {
            horizontal,
            vertical,
        } => P::Physical {
            horizontal: transpose(vertical),
            vertical: transpose(horizontal),
        },
        P::Logical { block, inline } => P::Logical {
            block: inline,
            inline: block,
        },
        P::SelfLogical { block, inline } => P::SelfLogical {
            block: inline,
            inline: block,
        },
    };
    std::mem::swap(&mut s.align_self, &mut s.justify_self);
}

/// The font rules of the stylesheets that apply in a pass, in source order: the
/// `@font-palette-values` and `@font-feature-values` rules, and the index of the feature value
/// rules by lower-cased family name (each list holds source-order rule indexes).
#[derive(Clone, Copy)]
struct FontRules<'a> {
    palettes: &'a [crate::FontPaletteValues],
    feature_values: &'a [FontFeatureValues],
    feature_family_index: &'a HashMap<String, Vec<usize>>,
}

/// Computes the style of one element from its cascaded declarations and its parent's style.
#[allow(clippy::too_many_arguments)]
fn compute_element(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
    pextra: &Extra,
    rem: f32,
    rlh: f32,
    root: bool,
    vp: Viewport,
    cq: crate::container::CqUnits,
    fonts: &dyn crate::FontMetricsSource,
    font_rules: FontRules<'_>,
) -> (ComputedStyle, Extra) {
    compute_element_inner(
        cascaded, parent, pextra, rem, rlh, root, vp, cq, fonts, font_rules, false,
    )
}

/// [`compute_element`] for a `::first-letter` style: `initial-letter` applies only to it
/// (the engine does not support the property on a block container's first inline child).
#[allow(clippy::too_many_arguments)]
fn compute_element_letter(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
    pextra: &Extra,
    rem: f32,
    rlh: f32,
    root: bool,
    vp: Viewport,
    cq: crate::container::CqUnits,
    fonts: &dyn crate::FontMetricsSource,
    font_rules: FontRules<'_>,
) -> (ComputedStyle, Extra) {
    compute_element_inner(
        cascaded, parent, pextra, rem, rlh, root, vp, cq, fonts, font_rules, true,
    )
}

#[allow(clippy::too_many_arguments)]
fn compute_element_inner(
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
    pextra: &Extra,
    rem: f32,
    rlh: f32,
    root: bool,
    vp: Viewport,
    cq: crate::container::CqUnits,
    fonts: &dyn crate::FontMetricsSource,
    font_rules: FontRules<'_>,
    initial_letter: bool,
) -> (ComputedStyle, Extra) {
    let mut s = ComputedStyle::default();
    let x = compute_element_into(
        &mut s,
        cascaded,
        parent,
        pextra,
        rem,
        rlh,
        root,
        vp,
        cq,
        fonts,
        font_rules,
        initial_letter,
        false,
    );
    (s, x)
}

/// [`compute_element`] writing the style into `s`, which must be `ComputedStyle::default()`
/// (every property this does not set keeps its initial value). A style is several KB: computing
/// it where it is stored saves copying it there.
#[allow(clippy::too_many_arguments)]
fn compute_element_into(
    s: &mut ComputedStyle,
    cascaded: &[Option<DeclValue>; PROP_COUNT],
    parent: &ComputedStyle,
    pextra: &Extra,
    rem: f32,
    rlh: f32,
    root: bool,
    vp: Viewport,
    cq: crate::container::CqUnits,
    fonts: &dyn crate::FontMetricsSource,
    font_rules: FontRules<'_>,
    initial_letter: bool,
    inside_svg: bool,
) -> Extra {
    let mut x = Extra::default();

    // font-size first: every other length may depend on it. `ch`/`ex` in it use the parent's font.
    // `math-style` and `math-depth` come before `font-size` because `font-size: math` scales
    // by the depth; `auto-add` reads the inherited `math-style` (the parent's).
    s.math_style = match act(cascaded, Prop::MathStyle) {
        Act::Inherit => parent.math_style,
        Act::Initial => crate::MathStyle::Normal,
        Act::Value(Value::MathStyle(v)) => *v,
        Act::Value(_) => parent.math_style,
    };
    s.math_depth = match act(cascaded, Prop::MathDepth) {
        Act::Inherit => parent.math_depth,
        Act::Initial => 0,
        Act::Value(Value::MathDepth(d)) => {
            math_depth_value(d, parent.math_depth, parent.math_style)
        }
        Act::Value(_) => parent.math_depth,
    };
    let parent_ctx = Ctx::with_ratios(parent.font_size, rem, vp, unit_ratios(fonts, parent))
        .with_cq(cq)
        .with_lh(line_height_px(fonts, parent))
        .with_rlh(rlh);
    let fs = match act(cascaded, Prop::FontSize) {
        Act::Inherit => parent.font_size,
        Act::Initial => MEDIUM_FONT_SIZE,
        Act::Value(Value::FontSize(v)) => {
            font_size_value(v, parent, &parent_ctx, fonts, s.math_depth)
        }
        Act::Value(_) => parent.font_size,
    };
    let family = match act(cascaded, Prop::FontFamily) {
        Act::Initial => None,
        Act::Value(Value::FontFamily(v, names, list)) => {
            Some((*v, names.clone(), Some(Arc::clone(list))))
        }
        Act::Inherit | Act::Value(_) => Some((
            parent.font_family,
            parent.font_family_names.clone(),
            parent.font_family_list.clone(),
        )),
    };
    if let Some(f) = family {
        (s.font_family, s.font_family_names, s.font_family_list) = f;
    }
    x.font_basis = match act(cascaded, Prop::FontSize) {
        Act::Initial => FontBasis::Keyword(MEDIUM_FONT_SIZE),
        Act::Value(Value::FontSize(v)) => match v {
            FontSizeValue::Absolute(px) => FontBasis::Keyword(*px),
            FontSizeValue::Length(Length::Em(_) | Length::Ex(_) | Length::Ch(_))
            | FontSizeValue::Percent(_)
            | FontSizeValue::Smaller
            | FontSizeValue::Larger
            | FontSizeValue::Math
                if pextra.font_basis != FontBasis::Absolute =>
            {
                FontBasis::Relative
            }
            _ => FontBasis::Absolute,
        },
        Act::Inherit | Act::Value(_) => pextra.font_basis,
    };
    let (parent_mono, mono) = (is_monospace(parent), is_monospace(s));
    let own = matches!(
        act(cascaded, Prop::FontSize),
        Act::Initial | Act::Value(Value::FontSize(_))
    );
    let fs = if own || mono != parent_mono {
        monospace_size(fs, x.font_basis, parent_mono, mono)
    } else {
        fs
    };
    let fs = clamp_font_size(fs);
    s.font_size = fs;

    // `color-scheme` is inherited and independent of every other property: compute it first so
    // that `light-dark()` in the colours below resolves against this element's scheme.
    s.color_scheme = match act(cascaded, Prop::ColorScheme) {
        Act::Inherit => parent.color_scheme,
        Act::Value(Value::ColorScheme(v)) => *v,
        Act::Initial | Act::Value(_) => ColorScheme::Normal,
    };
    let dark = s.color_scheme.uses_dark();
    s.color = match act(cascaded, Prop::Color) {
        Act::Inherit | Act::Value(Value::Color(ColorValue::CurrentColor)) => parent.color,
        Act::Initial if dark => Color::WHITE,
        Act::Initial => Color::BLACK,
        Act::Value(Value::Color(c)) => c.resolve(parent.color, dark),
        Act::Value(_) => parent.color,
    };
    // `accent-color` and `caret-color` take `currentcolor` from the element's own `color`.
    let own_color = |v: &Option<ColorValue>| match v {
        None => None,
        Some(ColorValue::CurrentColor) => Some(s.color),
        Some(c) => Some(c.resolve(s.color, dark)),
    };
    s.accent_color = match act(cascaded, Prop::AccentColor) {
        Act::Inherit => parent.accent_color,
        Act::Value(Value::ColorAuto(v)) => own_color(v),
        Act::Initial | Act::Value(_) => None,
    };
    s.caret_color = match act(cascaded, Prop::CaretColor) {
        Act::Inherit => parent.caret_color,
        Act::Value(Value::ColorAuto(v)) => own_color(v),
        Act::Initial | Act::Value(_) => None,
    };

    s.display = match act(cascaded, Prop::Display) {
        Act::Inherit => parent.display,
        Act::Initial => Display::Inline,
        Act::Value(Value::Display(d)) => *d,
        Act::Value(_) => Display::Inline,
    };

    s.font_weight = match act(cascaded, Prop::FontWeight) {
        Act::Inherit => parent.font_weight,
        Act::Initial => 400,
        Act::Value(Value::FontWeight(w)) => match *w {
            FontWeightValue::Absolute(n) => n,
            FontWeightValue::Bolder => bolder(parent.font_weight),
            FontWeightValue::Lighter => lighter(parent.font_weight),
        },
        Act::Value(_) => parent.font_weight,
    };
    s.font_style = match act(cascaded, Prop::FontStyle) {
        Act::Inherit => parent.font_style,
        Act::Initial => FontStyle::Normal,
        Act::Value(Value::FontStyle(v)) => *v,
        Act::Value(_) => parent.font_style,
    };
    s.font_palette = match act(cascaded, Prop::FontPalette) {
        Act::Initial => crate::FontPalette::Normal,
        Act::Value(Value::FontPalette(v)) => v.clone(),
        _ => parent.font_palette.clone(),
    };
    s.font_variant_caps = match act(cascaded, Prop::FontVariantCaps) {
        Act::Inherit => parent.font_variant_caps,
        Act::Initial => FontVariantCaps::Normal,
        Act::Value(Value::FontVariantCaps(v)) => *v,
        Act::Value(_) => parent.font_variant_caps,
    };
    s.font_variant_ligatures = match act(cascaded, Prop::FontVariantLigatures) {
        Act::Inherit => parent.font_variant_ligatures,
        Act::Initial => FontVariantLigatures::default(),
        Act::Value(Value::FontVariantLigatures(v)) => *v,
        Act::Value(_) => parent.font_variant_ligatures,
    };
    s.font_variant_alternates = match act(cascaded, Prop::FontVariantAlternates) {
        Act::Inherit => (*parent.font_variant_alternates).clone(),
        Act::Initial => FontVariantAlternates::default(),
        Act::Value(Value::FontVariantAlternates(v)) => v.clone(),
        Act::Value(_) => (*parent.font_variant_alternates).clone(),
    }
    .into();
    s.font_kerning = match act(cascaded, Prop::FontKerning) {
        Act::Inherit => parent.font_kerning,
        Act::Initial => FontKerning::Auto,
        Act::Value(Value::FontKerning(v)) => *v,
        Act::Value(_) => parent.font_kerning,
    };
    s.font_optical_sizing = match act(cascaded, Prop::FontOpticalSizing) {
        Act::Inherit => parent.font_optical_sizing,
        Act::Initial => FontOpticalSizing::Auto,
        Act::Value(Value::FontOpticalSizing(v)) => *v,
        Act::Value(_) => parent.font_optical_sizing,
    };
    s.font_variation_settings = match act(cascaded, Prop::FontVariationSettings) {
        Act::Inherit => parent.font_variation_settings.clone(),
        Act::Initial => Vec::new(),
        Act::Value(Value::FontVariationSettings(v)) => v.clone(),
        Act::Value(_) => parent.font_variation_settings.clone(),
    };
    // `unit_ratios` reads the element's optical sizing and variation settings, so build the
    // context that resolves these two properties after they are known.
    let ctx = Ctx::with_ratios(fs, rem, vp, unit_ratios(fonts, s))
        .with_cq(cq)
        .with_lh(line_height_px(fonts, parent))
        .with_rlh(rlh);
    s.font_stretch = match act(cascaded, Prop::FontStretch) {
        Act::Initial => 100.,
        Act::Value(Value::Number(v)) => v.resolve(&ctx).max(0.0),
        _ => parent.font_stretch,
    };
    s.font_size_adjust = match act(cascaded, Prop::FontSizeAdjust) {
        Act::Inherit => parent.font_size_adjust,
        Act::Initial => FontSizeAdjust::None,
        Act::Value(Value::FontSizeAdjust(v)) => match v {
            crate::font_features::SpecSizeAdjust::None => FontSizeAdjust::None,
            crate::font_features::SpecSizeAdjust::FromFont(m) => FontSizeAdjust::FromFont(*m),
            crate::font_features::SpecSizeAdjust::Ratio(m, n) => {
                m.with_ratio(clamp_non_negative(n.resolve(&ctx)).min(crate::MAX_SIZE_ADJUST))
            }
        },
        Act::Value(_) => parent.font_size_adjust,
    };
    // All font properties are now set; rebuild the context so `ch`/`ex` and `lh` see them.
    let ctx = Ctx::with_ratios(fs, rem, vp, unit_ratios(fonts, s))
        .with_cq(cq)
        .with_lh(line_height_px(fonts, parent))
        .with_rlh(rlh);
    s.font_variant_numeric = match act(cascaded, Prop::FontVariantNumeric) {
        Act::Inherit => parent.font_variant_numeric,
        Act::Initial => FontVariantNumeric::default(),
        Act::Value(Value::FontVariantNumeric(v)) => *v,
        Act::Value(_) => parent.font_variant_numeric,
    };
    s.font_variant_east_asian = match act(cascaded, Prop::FontVariantEastAsian) {
        Act::Inherit => parent.font_variant_east_asian,
        Act::Initial => FontVariantEastAsian::default(),
        Act::Value(Value::FontVariantEastAsian(v)) => *v,
        Act::Value(_) => parent.font_variant_east_asian,
    };
    s.font_variant_position = match act(cascaded, Prop::FontVariantPosition) {
        Act::Inherit => parent.font_variant_position,
        Act::Initial => FontVariantPosition::Normal,
        Act::Value(Value::FontVariantPosition(v)) => *v,
        Act::Value(_) => parent.font_variant_position,
    };
    s.font_variant_emoji = match act(cascaded, Prop::FontVariantEmoji) {
        Act::Inherit => parent.font_variant_emoji,
        Act::Initial => FontVariantEmoji::Normal,
        Act::Value(Value::FontVariantEmoji(v)) => *v,
        Act::Value(_) => parent.font_variant_emoji,
    };
    s.font_feature_settings = match act(cascaded, Prop::FontFeatureSettings) {
        Act::Inherit => parent.font_feature_settings.clone(),
        Act::Initial => Vec::new(),
        Act::Value(Value::FontFeatureSettings(v)) => v.clone(),
        Act::Value(_) => parent.font_feature_settings.clone(),
    };
    s.font_synthesis_weight = match act(cascaded, Prop::FontSynthesisWeight) {
        Act::Inherit => parent.font_synthesis_weight,
        Act::Initial => true,
        Act::Value(Value::FontSynthesis(v)) => *v,
        Act::Value(_) => parent.font_synthesis_weight,
    };
    s.font_synthesis_style = match act(cascaded, Prop::FontSynthesisStyle) {
        Act::Inherit => parent.font_synthesis_style,
        Act::Initial => true,
        Act::Value(Value::FontSynthesis(v)) => *v,
        Act::Value(_) => parent.font_synthesis_style,
    };
    s.font_synthesis_small_caps = match act(cascaded, Prop::FontSynthesisSmallCaps) {
        Act::Inherit => parent.font_synthesis_small_caps,
        Act::Initial => true,
        Act::Value(Value::FontSynthesis(v)) => *v,
        Act::Value(_) => parent.font_synthesis_small_caps,
    };
    s.font_synthesis_position = match act(cascaded, Prop::FontSynthesisPosition) {
        Act::Inherit => parent.font_synthesis_position,
        Act::Initial => true,
        Act::Value(Value::FontSynthesis(v)) => *v,
        Act::Value(_) => parent.font_synthesis_position,
    };
    s.font_palette_resolved =
        crate::font_palette::resolve(&s.font_palette, &s.font_family_names, font_rules.palettes);
    s.font_variant_alternates_resolved = crate::font_feature_values::resolve(
        &s.font_variant_alternates,
        &s.font_family_names,
        font_rules.feature_values,
        font_rules.feature_family_index,
    );
    s.resolve_variant_fallbacks(fonts);
    if let FontSizeAdjust::FromFont(metric) = s.font_size_adjust {
        crate::values::note_font_unit();
        let r = fonts.aspect_ratio(s, metric);
        s.font_size_adjust = if r.is_finite() && r > 0. {
            metric.with_ratio(r.min(crate::MAX_SIZE_ADJUST))
        } else {
            FontSizeAdjust::None
        };
    }
    // Before every other property: they can use `lh`.
    s.line_height = match act(cascaded, Prop::LineHeight) {
        Act::Inherit => match pextra.line_height_factor {
            Some(f) => {
                x.line_height_factor = Some(f);
                LineHeight::Px(f * fs)
            }
            None => parent.line_height,
        },
        Act::Initial => LineHeight::Normal,
        Act::Value(Value::LineHeight(v)) => match v {
            LineHeightValue::Normal => LineHeight::Normal,
            LineHeightValue::Number(n) => {
                let n = clamp_non_negative(n.resolve(&ctx));
                x.line_height_factor = Some(n);
                LineHeight::Px(n * fs)
            }
            LineHeightValue::Length(l) => LineHeight::Px(l.resolve(&ctx)),
            LineHeightValue::Percent(p) => LineHeight::Px(p / 100.0 * fs),
            LineHeightValue::Calc(c) => LineHeight::Px(calc_px(c, &ctx, fs)),
        },
        Act::Value(_) => LineHeight::Normal,
    };
    if let LineHeight::Px(v) = &mut s.line_height {
        *v = clamp_non_negative(*v);
    }
    let own_lh = if root {
        root_line_height(fonts, s)
    } else {
        line_height_px(fonts, s)
    };
    let ctx = ctx.with_lh(own_lh);
    // The root's own non-font-affecting properties use its line height for `rlh`.
    let ctx = if root { ctx.with_rlh(own_lh) } else { ctx };
    s.direction = match act(cascaded, Prop::Direction) {
        Act::Inherit => parent.direction,
        Act::Initial => Direction::Ltr,
        Act::Value(Value::Direction(v)) => *v,
        Act::Value(_) => parent.direction,
    };
    s.writing_mode = match act(cascaded, Prop::WritingMode) {
        Act::Initial => WritingMode::HorizontalTb,
        Act::Value(Value::WritingMode(v)) => *v,
        Act::Inherit | Act::Value(_) => parent.writing_mode,
    };
    s.text_orientation = match act(cascaded, Prop::TextOrientation) {
        Act::Initial => TextOrientation::Mixed,
        Act::Value(Value::TextOrientation(v)) => *v,
        Act::Inherit | Act::Value(_) => parent.text_orientation,
    };
    s.text_combine_upright = match act(cascaded, Prop::TextCombineUpright) {
        Act::Initial => TextCombineUpright::None,
        Act::Value(Value::TextCombineUpright(v)) => *v,
        Act::Inherit | Act::Value(_) => parent.text_combine_upright,
    };
    s.text_autospace = match act(cascaded, Prop::TextAutospace) {
        Act::Initial => TextAutospace::NoAutospace,
        Act::Value(Value::TextAutospace(v)) => *v,
        Act::Inherit | Act::Value(_) => parent.text_autospace,
    };
    s.text_spacing_trim = match act(cascaded, Prop::TextSpacingTrim) {
        Act::Initial => TextSpacingTrim::Normal,
        Act::Value(Value::TextSpacingTrim(v)) => *v,
        Act::Inherit | Act::Value(_) => parent.text_spacing_trim,
    };
    s.ruby_position = match act(cascaded, Prop::RubyPosition) {
        Act::Initial => RubyPosition::Over,
        Act::Value(Value::RubyPosition(v)) => *v,
        Act::Inherit | Act::Value(_) => parent.ruby_position,
    };
    s.ruby_align = match act(cascaded, Prop::RubyAlign) {
        Act::Initial => RubyAlign::SpaceAround,
        Act::Value(Value::RubyAlign(v)) => *v,
        Act::Inherit | Act::Value(_) => parent.ruby_align,
    };
    s.unicode_bidi = match act(cascaded, Prop::UnicodeBidi) {
        Act::Inherit => parent.unicode_bidi,
        Act::Initial => UnicodeBidi::Normal,
        Act::Value(Value::UnicodeBidi(v)) => *v,
        Act::Value(_) => UnicodeBidi::Normal,
    };
    // `match-parent` (CSS Text 3 §6.1) computes to the parent's value, with `start` / `end`
    // flipped when the element's `direction` differs from the parent's.
    let flipped = s.direction != parent.direction;
    s.text_align_char = match act(cascaded, Prop::TextAlign) {
        Act::Inherit | Act::Value(Value::TextAlignMatchParent) => parent.text_align_char,
        Act::Value(Value::TextAlignChar(c, _)) => Some(*c),
        _ => None,
    };
    s.text_align = match act(cascaded, Prop::TextAlign) {
        Act::Inherit => parent.text_align,
        Act::Initial => ComputedStyle::default().text_align,
        Act::Value(Value::TextAlign(v) | Value::TextAlignChar(_, v)) => *v,
        Act::Value(Value::TextAlignMatchParent) => match (parent.text_align, flipped) {
            (TextAlign::Start, true) => TextAlign::End,
            (TextAlign::End, true) => TextAlign::Start,
            (v, _) => v,
        },
        Act::Value(_) => parent.text_align,
    };
    s.parent_align = parent.text_align.block_side();
    s.text_align_last = match act(cascaded, Prop::TextAlignLast) {
        Act::Inherit => parent.text_align_last,
        Act::Initial => ComputedStyle::default().text_align_last,
        Act::Value(Value::TextAlignLast(v)) => *v,
        Act::Value(_) => parent.text_align_last,
    };
    s.text_justify = match act(cascaded, Prop::TextJustify) {
        Act::Inherit => parent.text_justify,
        Act::Initial => ComputedStyle::default().text_justify,
        Act::Value(Value::TextJustify(v)) => *v,
        Act::Value(_) => parent.text_justify,
    };
    s.visibility = match act(cascaded, Prop::Visibility) {
        Act::Inherit => parent.visibility,
        Act::Initial => Visibility::Visible,
        Act::Value(Value::Visibility(v)) => *v,
        Act::Value(_) => parent.visibility,
    };
    s.appearance = match act(cascaded, Prop::Appearance) {
        Act::Inherit => parent.appearance,
        Act::Initial => crate::Appearance::None,
        Act::Value(Value::Appearance(v)) => *v,
        Act::Value(_) => crate::Appearance::None,
    };
    s.touch_action = match act(cascaded, Prop::TouchAction) {
        Act::Inherit => parent.touch_action,
        Act::Value(Value::TouchAction(v)) => *v,
        _ => crate::TouchAction::AUTO,
    };
    s.smooth_scroll = match act(cascaded, Prop::ScrollBehavior) {
        Act::Inherit => parent.smooth_scroll,
        Act::Value(Value::SmoothScroll(v)) => *v,
        _ => false,
    };
    s.scroll_snap_type = match act(cascaded, Prop::ScrollSnapType) {
        Act::Inherit => parent.scroll_snap_type,
        Act::Initial => crate::ScrollSnapType::None,
        Act::Value(Value::ScrollSnapType(v)) => *v,
        Act::Value(_) => crate::ScrollSnapType::None,
    };
    s.scroll_snap_align = match act(cascaded, Prop::ScrollSnapAlign) {
        Act::Inherit => parent.scroll_snap_align,
        Act::Initial => crate::ScrollSnapAlign::default(),
        Act::Value(Value::ScrollSnapAlign(v)) => *v,
        Act::Value(_) => crate::ScrollSnapAlign::default(),
    };
    s.scroll_snap_stop = match act(cascaded, Prop::ScrollSnapStop) {
        Act::Inherit => parent.scroll_snap_stop,
        Act::Initial => crate::ScrollSnapStop::Normal,
        Act::Value(Value::ScrollSnapStop(v)) => *v,
        Act::Value(_) => crate::ScrollSnapStop::Normal,
    };
    s.overscroll_x = match act(cascaded, Prop::OverscrollBehaviorX) {
        Act::Inherit => parent.overscroll_x,
        Act::Initial => OverscrollBehavior::Auto,
        Act::Value(Value::Overscroll(v)) => *v,
        Act::Value(_) => OverscrollBehavior::Auto,
    };
    s.overscroll_y = match act(cascaded, Prop::OverscrollBehaviorY) {
        Act::Inherit => parent.overscroll_y,
        Act::Initial => OverscrollBehavior::Auto,
        Act::Value(Value::Overscroll(v)) => *v,
        Act::Value(_) => OverscrollBehavior::Auto,
    };
    s.anchor_name = match act(cascaded, Prop::AnchorName) {
        Act::Inherit => (*parent.anchor_name).clone(),
        Act::Value(Value::AnchorName(n)) => n.clone(),
        Act::Initial | Act::Value(_) => Vec::new(),
    }
    .into();
    s.position_anchor = match act(cascaded, Prop::PositionAnchor) {
        Act::Inherit => parent.position_anchor.clone(),
        Act::Value(Value::PositionAnchor(n)) => n.clone(),
        Act::Initial | Act::Value(_) => None,
    };
    s.anchor_scope = match act(cascaded, Prop::AnchorScope) {
        Act::Inherit => parent.anchor_scope.clone(),
        Act::Value(Value::AnchorScope(v)) => v.clone(),
        Act::Initial | Act::Value(_) => crate::AnchorScope::None,
    };
    s.position_area = match act(cascaded, Prop::PositionArea) {
        Act::Inherit => parent.position_area.clone(),
        Act::Value(Value::PositionArea(v)) => v.clone(),
        Act::Initial | Act::Value(_) => crate::PositionArea::None,
    };
    s.position_try_fallbacks = match act(cascaded, Prop::PositionTryFallbacks) {
        Act::Inherit => (*parent.position_try_fallbacks).clone(),
        Act::Value(Value::PositionTryFallbacks(v)) => v.clone(),
        Act::Initial | Act::Value(_) => Vec::new(),
    }
    .into();
    s.position_try_order = match act(cascaded, Prop::PositionTryOrder) {
        Act::Inherit => parent.position_try_order,
        Act::Value(Value::PositionTryOrder(v)) => *v,
        Act::Initial | Act::Value(_) => crate::PositionTryOrder::Normal,
    };
    s.interpolate_size = match act(cascaded, Prop::InterpolateSize) {
        Act::Inherit => parent.interpolate_size,
        Act::Value(Value::InterpolateSize(v)) => *v,
        Act::Initial | Act::Value(_) => crate::InterpolateSize::NumericOnly,
    };
    s.pointer_events = match act(cascaded, Prop::PointerEvents) {
        Act::Inherit => parent.pointer_events,
        Act::Initial => PointerEvents::Auto,
        Act::Value(Value::PointerEvents(v)) => *v,
        Act::Value(_) => parent.pointer_events,
    };
    (s.cursor, s.cursor_images) = match act(cascaded, Prop::Cursor) {
        Act::Initial => (Cursor::Auto, Default::default()),
        Act::Value(Value::Cursor(v, images)) => (*v, images.clone()),
        Act::Inherit | Act::Value(_) => (parent.cursor, parent.cursor_images.clone()),
    };
    s.user_select = match act(cascaded, Prop::UserSelect) {
        Act::Inherit => parent.user_select,
        // The initial value is also `auto` (CSS UI 4 §6.2).
        Act::Initial | Act::Value(Value::UserSelect(UserSelect::Auto)) => {
            match parent.user_select {
                UserSelect::None => UserSelect::None,
                UserSelect::All => UserSelect::All,
                _ => UserSelect::Auto,
            }
        }
        Act::Value(Value::UserSelect(v)) => *v,
        Act::Value(_) => parent.user_select,
    };
    s.white_space_collapse = match act(cascaded, Prop::WhiteSpaceCollapse) {
        Act::Inherit => parent.white_space_collapse,
        Act::Initial => WhiteSpaceCollapse::Collapse,
        Act::Value(Value::WhiteSpaceCollapse(v)) => *v,
        Act::Value(_) => parent.white_space_collapse,
    };
    s.white_space_trim = match act(cascaded, Prop::WhiteSpaceTrim) {
        Act::Inherit => parent.white_space_trim,
        Act::Initial => WhiteSpaceTrim::NONE,
        Act::Value(Value::WhiteSpaceTrim(v)) => *v,
        Act::Value(_) => WhiteSpaceTrim::NONE,
    };
    s.text_wrap_mode = match act(cascaded, Prop::TextWrapMode) {
        Act::Inherit => parent.text_wrap_mode,
        Act::Value(Value::TextWrapMode(v)) => *v,
        Act::Initial | Act::Value(_) => TextWrapMode::Wrap,
    };
    s.text_wrap_style = match act(cascaded, Prop::TextWrapStyle) {
        Act::Inherit => parent.text_wrap_style,
        Act::Value(Value::TextWrapStyle(v)) => *v,
        Act::Initial | Act::Value(_) => TextWrapStyle::Auto,
    };
    s.text_box_trim = match act(cascaded, Prop::TextBoxTrim) {
        Act::Inherit => parent.text_box_trim,
        Act::Initial => crate::TextBoxTrim::None,
        Act::Value(Value::TextBoxTrim(v)) => *v,
        Act::Value(_) => crate::TextBoxTrim::None,
    };
    s.text_box_edge = match act(cascaded, Prop::TextBoxEdge) {
        Act::Inherit => parent.text_box_edge,
        Act::Initial => crate::TextBoxEdge::Auto,
        Act::Value(Value::TextBoxEdge(v)) => *v,
        Act::Value(_) => parent.text_box_edge,
    };
    s.line_fit_edge = match act(cascaded, Prop::LineFitEdge) {
        Act::Inherit => parent.line_fit_edge,
        Act::Initial => crate::LineFitEdge::Leading,
        Act::Value(Value::LineFitEdge(v)) => *v,
        Act::Value(_) => parent.line_fit_edge,
    };
    (
        s.line_clamp,
        s.line_clamp_legacy,
        s.line_clamp_auto,
        s.block_ellipsis,
    ) = match act(cascaded, Prop::LineClamp) {
        Act::Inherit => (
            parent.line_clamp,
            parent.line_clamp_legacy,
            parent.line_clamp_auto,
            parent.block_ellipsis.clone(),
        ),
        Act::Value(Value::LineClamp(n, legacy, marker)) => (*n, *legacy, false, marker.clone()),
        Act::Value(Value::LineClampAuto(n, marker)) => (*n, false, true, marker.clone()),
        Act::Initial | Act::Value(_) => (None, false, false, crate::TextOverflowSide::Ellipsis),
    };
    s.webkit_box = match act(cascaded, Prop::WebkitBox) {
        Act::Inherit => parent.webkit_box,
        Act::Value(Value::Flag(v)) => *v,
        Act::Initial | Act::Value(_) => false,
    };
    s.webkit_box_vertical = match act(cascaded, Prop::WebkitBoxOrient) {
        Act::Inherit => parent.webkit_box_vertical,
        Act::Value(Value::Flag(v)) => *v,
        Act::Initial | Act::Value(_) => false,
    };
    s.webkit_flex = crate::WebkitFlex {
        align: match act(cascaded, Prop::WebkitBoxAlign) {
            Act::Inherit => parent.webkit_flex.align,
            Act::Value(Value::AlignItems(v)) => *v,
            Act::Initial | Act::Value(_) => Default::default(),
        },
        pack: match act(cascaded, Prop::WebkitBoxPack) {
            Act::Inherit => parent.webkit_flex.pack,
            Act::Value(Value::JustifyContent(v)) => *v,
            Act::Initial | Act::Value(_) => Default::default(),
        },
        reverse: match act(cascaded, Prop::WebkitBoxDirection) {
            Act::Inherit => parent.webkit_flex.reverse,
            Act::Value(Value::Flag(v)) => *v,
            Act::Initial | Act::Value(_) => false,
        },
        flex: match act(cascaded, Prop::WebkitBoxFlex) {
            Act::Inherit => parent.webkit_flex.flex,
            Act::Value(Value::Number(v)) => clamp_non_negative(v.resolve(&ctx)),
            Act::Initial | Act::Value(_) => 0.0,
        },
    };
    // A `-webkit-box` that clamps its lines stays a block container; any other is a flex container.
    let webkit_flex = s.webkit_box && !(s.webkit_box_vertical && s.line_clamp.is_some());
    if webkit_flex {
        s.display = match s.display {
            Display::InlineBlock => Display::InlineFlex,
            _ => Display::Flex,
        };
    }
    s.word_break = match act(cascaded, Prop::WordBreak) {
        Act::Inherit => parent.word_break,
        Act::Initial => WordBreak::Normal,
        Act::Value(Value::WordBreak(v)) => *v,
        Act::Value(_) => parent.word_break,
    };
    s.overflow_wrap = match act(cascaded, Prop::OverflowWrap) {
        Act::Inherit => parent.overflow_wrap,
        Act::Initial => OverflowWrap::Normal,
        Act::Value(Value::OverflowWrap(v)) => *v,
        Act::Value(_) => parent.overflow_wrap,
    };
    s.line_break = match act(cascaded, Prop::LineBreak) {
        Act::Inherit => parent.line_break,
        Act::Initial => LineBreak::Auto,
        Act::Value(Value::LineBreak(v)) => *v,
        Act::Value(_) => parent.line_break,
    };
    s.hyphens = match act(cascaded, Prop::Hyphens) {
        Act::Inherit => parent.hyphens,
        Act::Initial => Hyphens::Manual,
        Act::Value(Value::Hyphens(v)) => *v,
        Act::Value(_) => parent.hyphens,
    };
    (s.text_transform, s.text_transform_extra) = match act(cascaded, Prop::TextTransform) {
        Act::Inherit => (parent.text_transform, parent.text_transform_extra),
        Act::Initial => (TextTransform::None, TextTransformExtra::default()),
        Act::Value(Value::TextTransform(v, e)) => (*v, *e),
        Act::Value(_) => (parent.text_transform, parent.text_transform_extra),
    };
    s.letter_spacing = match act(cascaded, Prop::LetterSpacing) {
        Act::Inherit => parent.letter_spacing,
        Act::Initial => 0.0,
        Act::Value(Value::Lp(Lp::Len(l))) => clamp_length(l.resolve(&ctx)),
        Act::Value(Value::Lp(Lp::Percent(p))) => clamp_length(p / 100.0 * s.font_size),
        Act::Value(Value::Lp(Lp::Calc(c))) => clamp_length(calc_px(c, &ctx, s.font_size)),
        Act::Value(_) => parent.letter_spacing,
    };
    s.word_spacing = match act(cascaded, Prop::WordSpacing) {
        Act::Inherit => parent.word_spacing,
        Act::Initial => 0.0,
        Act::Value(Value::Lp(Lp::Len(l))) => clamp_length(l.resolve(&ctx)),
        Act::Value(Value::Lp(Lp::Percent(p))) => clamp_length(p / 100.0 * s.font_size),
        Act::Value(Value::Lp(Lp::Calc(c))) => clamp_length(calc_px(c, &ctx, s.font_size)),
        Act::Value(_) => parent.word_spacing,
    };
    s.tab_size = match act(cascaded, Prop::TabSize) {
        Act::Inherit => parent.tab_size,
        Act::Initial => TabSize::Count(8.0),
        Act::Value(Value::Number(n)) => TabSize::Count(clamp_non_negative(n.resolve(&ctx))),
        Act::Value(Value::Lp(Lp::Len(l))) => TabSize::Length(clamp_non_negative(l.resolve(&ctx))),
        Act::Value(Value::Lp(Lp::Calc(c))) => {
            TabSize::Length(clamp_non_negative(calc_px(c, &ctx, 0.0)))
        }
        Act::Value(_) => parent.tab_size,
    };
    s.border_spacing = match act(cascaded, Prop::BorderSpacing) {
        Act::Inherit => parent.border_spacing,
        Act::Initial => (0.0, 0.0),
        Act::Value(Value::Spacing(h, v)) => {
            let px = |l: &Lp| match l {
                Lp::Len(l) => clamp_non_negative(l.resolve(&ctx)),
                Lp::Calc(c) => clamp_non_negative(calc_px(c, &ctx, 0.0)),
                Lp::Percent(_) => 0.0,
            };
            (px(h), px(v))
        }
        Act::Value(_) => parent.border_spacing,
    };
    s.border_collapse = match act(cascaded, Prop::BorderCollapse) {
        Act::Inherit => parent.border_collapse,
        Act::Initial => BorderCollapse::Separate,
        Act::Value(Value::BorderCollapse(v)) => *v,
        Act::Value(_) => parent.border_collapse,
    };
    s.caption_side = match act(cascaded, Prop::CaptionSide) {
        Act::Inherit => parent.caption_side,
        Act::Initial => CaptionSide::Top,
        Act::Value(Value::CaptionSide(v)) => *v,
        Act::Value(_) => parent.caption_side,
    };
    s.contain = match act(cascaded, Prop::Contain) {
        Act::Inherit => parent.contain,
        Act::Value(Value::Contain(v)) => *v,
        _ => crate::Contain::NONE,
    };
    s.content_visibility = match act(cascaded, Prop::ContentVisibility) {
        Act::Inherit => parent.content_visibility,
        Act::Value(Value::ContentVisibility(v)) => *v,
        _ => crate::ContentVisibility::Visible,
    };
    s.contain_intrinsic_width = contain_intrinsic(
        cascaded,
        Prop::ContainIntrinsicWidth,
        parent.contain_intrinsic_width,
        &ctx,
    );
    s.contain_intrinsic_height = contain_intrinsic(
        cascaded,
        Prop::ContainIntrinsicHeight,
        parent.contain_intrinsic_height,
        &ctx,
    );
    s.table_layout = match act(cascaded, Prop::TableLayout) {
        Act::Inherit => parent.table_layout,
        Act::Initial => TableLayout::Auto,
        Act::Value(Value::TableLayout(v)) => *v,
        Act::Value(_) => TableLayout::Auto,
    };
    s.empty_cells = match act(cascaded, Prop::EmptyCells) {
        Act::Inherit => parent.empty_cells,
        Act::Initial => EmptyCells::Show,
        Act::Value(Value::EmptyCells(v)) => *v,
        Act::Value(_) => parent.empty_cells,
    };
    s.text_indent = match act(cascaded, Prop::TextIndent) {
        Act::Inherit => parent.text_indent.clone(),
        Act::Initial => LengthPercentage::Px(0.0),
        Act::Value(Value::TextIndent(v, _, _)) => resolve_lp(v, &ctx),
        Act::Value(_) => parent.text_indent.clone(),
    };
    (s.text_indent_hanging, s.text_indent_each_line) = match act(cascaded, Prop::TextIndent) {
        Act::Inherit => (parent.text_indent_hanging, parent.text_indent_each_line),
        Act::Value(Value::TextIndent(_, hanging, each_line)) => (*hanging, *each_line),
        Act::Initial => (false, false),
        Act::Value(_) => (parent.text_indent_hanging, parent.text_indent_each_line),
    };
    s.vertical_align = match act(cascaded, Prop::VerticalAlign) {
        Act::Inherit => parent.vertical_align.clone(),
        Act::Initial => VerticalAlign::Baseline,
        Act::Value(Value::VerticalAlign(v)) => v.clone(),
        Act::Value(Value::Lp(v)) => VerticalAlign::Length(resolve_lp(v, &ctx)),
        Act::Value(_) => VerticalAlign::Baseline,
    };
    s.baseline_source = match act(cascaded, Prop::BaselineSource) {
        Act::Inherit => parent.baseline_source,
        Act::Value(Value::BaselineSource(v)) => *v,
        Act::Initial | Act::Value(_) => crate::BaselineSource::Auto,
    };
    s.alignment_baseline = match act(cascaded, Prop::AlignmentBaseline) {
        Act::Inherit => parent.alignment_baseline,
        Act::Value(Value::AlignmentBaseline(v)) => *v,
        Act::Initial | Act::Value(_) => crate::AlignmentBaseline::Baseline,
    };
    s.dominant_baseline = match act(cascaded, Prop::DominantBaseline) {
        Act::Inherit => parent.dominant_baseline,
        Act::Value(Value::DominantBaseline(v)) => *v,
        Act::Initial | Act::Value(_) => crate::DominantBaseline::Auto,
    };
    s.list_style_type = match act(cascaded, Prop::ListStyleType) {
        Act::Inherit => parent.list_style_type.clone(),
        Act::Initial => ComputedStyle::default().list_style_type,
        Act::Value(Value::ListStyleType(v)) => v.clone(),
        Act::Value(_) => parent.list_style_type.clone(),
    };
    (s.list_style_image, s.list_style_image_set) = match act(cascaded, Prop::ListStyleImage) {
        Act::Initial => (None, None),
        Act::Value(Value::ListStyleImage(v)) => match v {
            Some(crate::background::SpecImg::Url(u)) => (Some(Arc::from(u.as_str())), None),
            Some(crate::background::SpecImg::Set(set)) => {
                let set = select_image_set(set, ctx.dpr);
                (set.chosen().map(|o| o.url.clone()), Some(set))
            }
            _ => (None, None),
        },
        _ => (
            parent.list_style_image.clone(),
            parent.list_style_image_set.clone(),
        ),
    };
    s.list_style_position = match act(cascaded, Prop::ListStylePosition) {
        Act::Inherit => parent.list_style_position,
        Act::Initial => ComputedStyle::default().list_style_position,
        Act::Value(Value::ListStylePosition(v)) => *v,
        Act::Value(_) => parent.list_style_position,
    };

    s.text_decoration_line = match act(cascaded, Prop::TextDecorationLine) {
        Act::Inherit => parent.text_decoration_line,
        Act::Initial => TextDecorationLine::NONE,
        Act::Value(Value::TextDecorationLine(v)) => *v,
        Act::Value(_) => TextDecorationLine::NONE,
    };
    s.text_decoration_color = match act(cascaded, Prop::TextDecorationColor) {
        Act::Inherit => parent.text_decoration_color,
        Act::Initial => s.color,
        Act::Value(Value::Color(c)) => c.resolve(s.color, dark),
        Act::Value(_) => s.color,
    };
    s.text_emphasis_style = match act(cascaded, Prop::TextEmphasisStyle) {
        Act::Inherit => parent.text_emphasis_style.clone(),
        Act::Value(Value::TextEmphasisStyle(v)) => v.clone(),
        Act::Initial | Act::Value(_) => TextEmphasisStyle::None,
    };
    s.text_emphasis_color = match act(cascaded, Prop::TextEmphasisColor) {
        Act::Inherit => parent.text_emphasis_color,
        Act::Value(Value::Color(ColorValue::Color(c))) => Some(*c),
        Act::Value(Value::Color(c @ ColorValue::Deferred(_))) => Some(c.resolve(s.color, dark)),
        Act::Initial | Act::Value(_) => None,
    };
    s.text_emphasis_position = match act(cascaded, Prop::TextEmphasisPosition) {
        Act::Inherit => parent.text_emphasis_position,
        Act::Value(Value::TextEmphasisPosition(v)) => *v,
        Act::Initial | Act::Value(_) => TextEmphasisPosition::default(),
    };
    s.webkit_text_stroke_width = match act(cascaded, Prop::WebkitTextStrokeWidth) {
        Act::Inherit => parent.webkit_text_stroke_width,
        Act::Value(Value::TextStrokeWidth(w)) => resolve_text_stroke_width(w, &ctx),
        Act::Initial | Act::Value(_) => 0.0,
    };
    s.webkit_text_stroke_color = match act(cascaded, Prop::WebkitTextStrokeColor) {
        Act::Inherit => parent.webkit_text_stroke_color,
        Act::Value(Value::Color(ColorValue::Color(c))) => Some(*c),
        Act::Value(Value::Color(c @ ColorValue::Deferred(_))) => Some(c.resolve(s.color, dark)),
        Act::Initial | Act::Value(_) => None,
    };
    s.webkit_text_fill_color = match act(cascaded, Prop::WebkitTextFillColor) {
        Act::Inherit => parent.webkit_text_fill_color,
        Act::Value(Value::Color(ColorValue::Color(c))) => Some(*c),
        Act::Value(Value::Color(c @ ColorValue::Deferred(_))) => Some(c.resolve(s.color, dark)),
        Act::Initial | Act::Value(_) => None,
    };
    s.paint_order = match act(cascaded, Prop::PaintOrder) {
        Act::Inherit => parent.paint_order,
        Act::Value(Value::PaintOrder(v)) => *v,
        Act::Initial | Act::Value(_) => crate::PaintOrder::NORMAL,
    };
    (s.svg, s.svg_own) = crate::svg::compute(
        (&parent.svg, &parent.svg_own),
        |p| match act(cascaded, p) {
            Act::Inherit => crate::svg::Given::Inherit,
            Act::Value(Value::Svg(v)) => crate::svg::Given::Value(v),
            Act::Initial | Act::Value(_) => crate::svg::Given::Initial,
        },
        |v| resolve_lp(v, &ctx),
        (s.color, dark),
    );
    s.text_decoration_style = match act(cascaded, Prop::TextDecorationStyle) {
        Act::Inherit => parent.text_decoration_style,
        Act::Value(Value::TextDecorationStyle(v)) => *v,
        Act::Initial | Act::Value(_) => TextDecorationStyle::Solid,
    };
    s.text_decoration_thickness = match act(cascaded, Prop::TextDecorationThickness) {
        Act::Inherit => parent.text_decoration_thickness,
        Act::Value(Value::TextDecorationThickness(v)) => match v {
            ThicknessValue::Auto => TextDecorationThickness::Auto,
            ThicknessValue::FromFont => TextDecorationThickness::FromFont,
            ThicknessValue::Lp(Lp::Len(l)) => {
                TextDecorationThickness::Px(clamp_non_negative(l.resolve(&ctx)))
            }
            ThicknessValue::Lp(Lp::Percent(p)) => {
                TextDecorationThickness::Em(clamp_non_negative(*p / 100.0))
            }
            ThicknessValue::Lp(Lp::Calc(c)) => {
                TextDecorationThickness::Px(clamp_non_negative(calc_px(c, &ctx, s.font_size)))
            }
        },
        Act::Initial | Act::Value(_) => TextDecorationThickness::Auto,
    };
    s.text_underline_offset = match act(cascaded, Prop::TextUnderlineOffset) {
        Act::Inherit => parent.text_underline_offset,
        Act::Value(Value::TextUnderlineOffset(Some(lp))) => match lp {
            Lp::Len(l) => TextUnderlineOffset::Px(clamp_length(l.resolve(&ctx))),
            Lp::Percent(p) => {
                TextUnderlineOffset::Em(clamp_to(*p / 100.0, -MAX_LENGTH, MAX_LENGTH))
            }
            Lp::Calc(c) => TextUnderlineOffset::Px(clamp_length(calc_px(c, &ctx, s.font_size))),
        },
        Act::Initial | Act::Value(_) => TextUnderlineOffset::Auto,
    };
    s.text_underline_position = match act(cascaded, Prop::TextUnderlinePosition) {
        Act::Inherit => parent.text_underline_position,
        Act::Value(Value::TextUnderlinePosition(v)) => *v,
        Act::Initial | Act::Value(_) => TextUnderlinePosition::Auto,
    };
    s.text_decoration_skip_ink = match act(cascaded, Prop::TextDecorationSkipInk) {
        Act::Inherit => parent.text_decoration_skip_ink,
        Act::Value(Value::TextDecorationSkipInk(v)) => *v,
        Act::Initial | Act::Value(_) => TextDecorationSkipInk::Auto,
    };
    s.hanging_punctuation = match act(cascaded, Prop::HangingPunctuation) {
        Act::Inherit => parent.hanging_punctuation,
        Act::Value(Value::HangingPunctuation(v)) => *v,
        Act::Initial | Act::Value(_) => crate::HangingPunctuation::default(),
    };
    s.initial_letter = if initial_letter {
        match act(cascaded, Prop::InitialLetter) {
            Act::Inherit => parent.initial_letter,
            Act::Value(Value::InitialLetter(v)) => *v,
            Act::Initial | Act::Value(_) => crate::InitialLetter::Normal,
        }
    } else {
        crate::InitialLetter::Normal
    };
    s.transition = compute_transition(cascaded, parent);
    s.animation = compute_animation(cascaded, parent, &ctx);
    s.scroll_timeline = compute_scroll_timeline(cascaded, parent);
    s.view_timeline = compute_view_timeline(cascaded, parent);
    s.opacity = match act(cascaded, Prop::Opacity) {
        Act::Inherit => parent.opacity,
        Act::Initial => 1.0,
        Act::Value(Value::Opacity(o)) => clamp_to(o.resolve(&ctx), 0.0, 1.0),
        Act::Value(_) => 1.0,
    };
    s.zoom = match act(cascaded, Prop::Zoom) {
        Act::Inherit => parent.zoom,
        Act::Initial => crate::Zoom::Factor(1.0),
        Act::Value(Value::Zoom(z)) => *z,
        Act::Value(_) => crate::Zoom::Factor(1.0),
    };
    s.effective_zoom = match s.zoom {
        crate::Zoom::Reset => 1.0,
        crate::Zoom::Factor(f) => {
            let z = parent.effective_zoom * f;
            if z.is_finite() {
                z.clamp(0.0, crate::MAX_ZOOM)
            } else {
                crate::MAX_ZOOM
            }
        }
    };
    // CSS `zoom` does not apply inside SVG content: the zoom of an SVG ancestor
    // resets to 1 when entering its subtree (the SVG image is scaled as a whole).
    if inside_svg {
        s.effective_zoom = 1.0;
    }

    s.position = match act(cascaded, Prop::Position) {
        Act::Inherit => parent.position,
        Act::Initial => Position::Static,
        Act::Value(Value::Position(v)) => *v,
        Act::Value(_) => Position::Static,
    };
    s.float = match act(cascaded, Prop::Float) {
        Act::Inherit => parent.float,
        Act::Initial => Float::None,
        Act::Value(Value::Float(v)) => *v,
        Act::Value(_) => Float::None,
    };
    s.clear = match act(cascaded, Prop::Clear) {
        Act::Inherit => parent.clear,
        Act::Initial => Clear::None,
        Act::Value(Value::Clear(v)) => *v,
        Act::Value(_) => Clear::None,
    };
    // CSS 2.1 §9.7: an out-of-flow or floated box is blockified (a `float` has no effect
    // on an absolutely positioned box, which blockifies it anyway).
    if matches!(s.position, Position::Absolute | Position::Fixed) || s.float != Float::None {
        s.inline_origin = matches!(
            s.display,
            Display::Inline
                | Display::InlineBlock
                | Display::InlineFlex
                | Display::InlineGrid
                | Display::InlineGridLanes
                | Display::InlineTable
                | Display::InlineMath
                | Display::Ruby
                | Display::RubyBase
                | Display::RubyText
                | Display::RubyBaseContainer
                | Display::RubyTextContainer
        );
        match s.display {
            Display::Inline | Display::InlineBlock => s.display = Display::Block,
            Display::InlineMath => s.display = Display::BlockMath,
            Display::InlineFlex => s.display = Display::Flex,
            Display::InlineGrid => s.display = Display::Grid,
            Display::InlineGridLanes => s.display = Display::GridLanes,
            Display::InlineTable => s.display = Display::Table,
            Display::Ruby => s.display = Display::Block,
            d if d.is_table_internal() || d.is_ruby_internal() => s.display = Display::Block,
            _ => {}
        }
    }
    if matches!(s.position, Position::Absolute | Position::Fixed) {
        s.float = Float::None;
    }
    // Decorations are not propagated to floating and absolutely positioned boxes, nor to the
    // contents of atomic inlines (CSS Text Decoration 3 §2) and to ruby annotations. An item of a
    // flex or grid container is no atomic inline, whatever its `display`; under `contents` the
    // container is not known here, and most often it is one.
    let atomic = matches!(
        s.display,
        Display::InlineBlock
            | Display::InlineFlex
            | Display::InlineGrid
            | Display::InlineGridLanes
            | Display::InlineTable
    ) && !matches!(
        parent.display,
        Display::Flex
            | Display::InlineFlex
            | Display::Grid
            | Display::InlineGrid
            | Display::GridLanes
            | Display::InlineGridLanes
            | Display::Contents
    );
    let stops = atomic
        || s.display == Display::RubyText
        || s.float != Float::None
        || matches!(s.position, Position::Absolute | Position::Fixed);
    let from_above: &[TextDecoration] = if stops { &[] } else { &parent.text_decorations };
    s.text_decorations = accumulate_decorations(
        from_above,
        TextDecoration {
            // `display: contents` has no box to decorate; what comes from above goes on.
            line: if s.display == Display::Contents {
                TextDecorationLine::NONE
            } else {
                s.text_decoration_line
            },
            color: s.text_decoration_color,
            style: s.text_decoration_style,
            thickness: s.text_decoration_thickness,
            underline_offset: s.text_underline_offset,
            underline_position: s.text_underline_position,
            skip_ink: s.text_decoration_skip_ink,
        },
    );
    s.z_index = match act(cascaded, Prop::ZIndex) {
        Act::Inherit => parent.z_index,
        Act::Initial => None,
        Act::Value(Value::ZIndex(z)) => z.as_ref().and_then(|n| int_value(n, &ctx)),
        Act::Value(_) => None,
    };
    let axis = |prop: Prop, parent: Overflow| match act(cascaded, prop) {
        Act::Inherit => parent,
        Act::Initial => Overflow::Visible,
        Act::Value(Value::Overflow(v)) => *v,
        Act::Value(_) => Overflow::Visible,
    };
    s.flex_direction = match act(cascaded, Prop::FlexDirection) {
        Act::Inherit => parent.flex_direction,
        Act::Initial => FlexDirection::Row,
        Act::Value(Value::FlexDirection(v)) => *v,
        Act::Value(_) => FlexDirection::Row,
    };
    s.flex_grow = match act(cascaded, Prop::FlexGrow) {
        Act::Inherit => parent.flex_grow,
        Act::Initial => 0.0,
        Act::Value(Value::Number(n)) => clamp_non_negative(n.resolve(&ctx)),
        Act::Value(_) => 0.0,
    };
    s.flex_shrink = match act(cascaded, Prop::FlexShrink) {
        Act::Inherit => parent.flex_shrink,
        Act::Initial => 1.0,
        Act::Value(Value::Number(n)) => clamp_non_negative(n.resolve(&ctx)),
        Act::Value(_) => 1.0,
    };
    s.flex_basis = match act(cascaded, Prop::FlexBasis) {
        Act::Inherit => parent.flex_basis.clone(),
        Act::Initial => FlexBasis::Auto,
        Act::Value(Value::Size(k)) => FlexBasis::Intrinsic(resolve_size_kw(k, &ctx)),
        // A `calc-size()` that simplified is a length-percentage; otherwise it stays a
        // size keyword that layout resolves against the item's main size.
        Act::Value(Value::CalcSize(k)) => match resolve_calc_size(k, &ctx) {
            (lpa, SizeKeyword::None) => flex_basis_of(lpa),
            (_, kw) => FlexBasis::Intrinsic(kw),
        },
        Act::Value(Value::FlexBasis(None)) => FlexBasis::Content,
        Act::Value(Value::FlexBasis(Some(v))) => flex_basis_of(resolve_lpa(v, &ctx)),
        Act::Value(_) => FlexBasis::Auto,
    };
    s.flex_wrap = match act(cascaded, Prop::FlexWrap) {
        Act::Inherit => parent.flex_wrap,
        Act::Value(Value::FlexWrap(v)) => *v,
        Act::Initial | Act::Value(_) => FlexWrap::NoWrap,
    };
    s.align_content = match act(cascaded, Prop::AlignContent) {
        Act::Inherit => parent.align_content,
        Act::Value(Value::AlignContent(v)) => *v,
        Act::Initial | Act::Value(_) => AlignContent::Stretch,
    };
    s.row_gap = gap_value(act(cascaded, Prop::RowGap), parent.row_gap.clone(), &ctx);
    s.column_gap = gap_value(
        act(cascaded, Prop::ColumnGap),
        parent.column_gap.clone(),
        &ctx,
    );
    s.column_count = match act(cascaded, Prop::ColumnCount) {
        Act::Inherit => parent.column_count,
        Act::Value(Value::ColumnCount(v)) => *v,
        Act::Initial | Act::Value(_) => None,
    };
    s.column_width = match act(cascaded, Prop::ColumnWidth) {
        Act::Inherit => parent.column_width,
        Act::Value(Value::ColumnWidth(Some(l))) => {
            let px = clamp_non_negative(resolve_border_width(l, &ctx));
            // A `calc()` that comes out at or below zero is not a usable width: `auto`.
            (px > 0.0).then_some(px)
        }
        Act::Initial | Act::Value(_) => None,
    };
    s.column_fill = match act(cascaded, Prop::ColumnFill) {
        Act::Inherit => parent.column_fill,
        Act::Value(Value::ColumnFill(v)) => *v,
        Act::Initial | Act::Value(_) => crate::ColumnFill::Balance,
    };
    s.column_span = match act(cascaded, Prop::ColumnSpan) {
        Act::Inherit => parent.column_span,
        Act::Value(Value::ColumnSpan(v)) => *v,
        Act::Initial | Act::Value(_) => crate::ColumnSpan::None,
    };
    s.break_before = match act(cascaded, Prop::BreakBefore) {
        Act::Inherit => parent.break_before,
        Act::Value(Value::BreakBetween(v)) => *v,
        Act::Initial | Act::Value(_) => crate::BreakBetween::Auto,
    };
    s.break_after = match act(cascaded, Prop::BreakAfter) {
        Act::Inherit => parent.break_after,
        Act::Value(Value::BreakBetween(v)) => *v,
        Act::Initial | Act::Value(_) => crate::BreakBetween::Auto,
    };
    s.break_inside = match act(cascaded, Prop::BreakInside) {
        Act::Inherit => parent.break_inside,
        Act::Value(Value::BreakInside(v)) => *v,
        Act::Initial | Act::Value(_) => crate::BreakInside::Auto,
    };
    s.orphans = match act(cascaded, Prop::Orphans) {
        Act::Inherit => parent.orphans,
        Act::Value(Value::FragmentLines(v)) => *v,
        Act::Initial | Act::Value(_) => 2,
    };
    s.widows = match act(cascaded, Prop::Widows) {
        Act::Inherit => parent.widows,
        Act::Value(Value::FragmentLines(v)) => *v,
        Act::Initial | Act::Value(_) => 2,
    };
    s.column_rule_style = gap_rule_style(
        act(cascaded, Prop::ColumnRuleStyle),
        &parent.column_rule_style,
        &ctx,
    );
    s.column_rule_width = gap_rule_width(
        act(cascaded, Prop::ColumnRuleWidth),
        &parent.column_rule_width,
        &ctx,
    );
    s.column_rule_color = gap_rule_color(
        act(cascaded, Prop::ColumnRuleColor),
        &parent.column_rule_color,
        s.color,
        dark,
        &ctx,
    );
    s.row_rule_style = gap_rule_style(
        act(cascaded, Prop::RowRuleStyle),
        &parent.row_rule_style,
        &ctx,
    );
    s.row_rule_width = gap_rule_width(
        act(cascaded, Prop::RowRuleWidth),
        &parent.row_rule_width,
        &ctx,
    );
    s.row_rule_color = gap_rule_color(
        act(cascaded, Prop::RowRuleColor),
        &parent.row_rule_color,
        s.color,
        dark,
        &ctx,
    );
    (s.grid_template_columns, s.grid_columns_extra) = template(
        act(cascaded, Prop::GridTemplateColumns),
        (&parent.grid_template_columns, &parent.grid_columns_extra),
        &ctx,
    );
    (s.grid_template_rows, s.grid_rows_extra) = template(
        act(cascaded, Prop::GridTemplateRows),
        (&parent.grid_template_rows, &parent.grid_rows_extra),
        &ctx,
    );
    s.grid_template_areas = match act(cascaded, Prop::GridTemplateAreas) {
        Act::Inherit => parent.grid_template_areas.clone(),
        Act::Value(Value::GridAreas(v)) => v.clone().map(Arc::new),
        Act::Initial | Act::Value(_) => None,
    };
    s.grid_auto_columns = track_list(
        act(cascaded, Prop::GridAutoColumns),
        &parent.grid_auto_columns,
        &ctx,
    );
    s.grid_auto_rows = track_list(
        act(cascaded, Prop::GridAutoRows),
        &parent.grid_auto_rows,
        &ctx,
    );
    s.grid_auto_flow = match act(cascaded, Prop::GridAutoFlow) {
        Act::Inherit => parent.grid_auto_flow,
        Act::Value(Value::GridAutoFlow(v)) => *v,
        Act::Initial | Act::Value(_) => GridAutoFlow::Row,
    };
    s.grid_lanes_direction = match act(cascaded, Prop::GridLanesDirection) {
        Act::Inherit => parent.grid_lanes_direction,
        Act::Value(Value::GridLanesDirection(v)) => *v,
        Act::Initial | Act::Value(_) => GridLanesDirection::default(),
    };
    s.fit_tolerance = match act(cascaded, Prop::FitTolerance) {
        Act::Inherit => parent.fit_tolerance.clone(),
        Act::Value(Value::FitTolerance(v)) => match v {
            crate::properties::SpecFitTolerance::Normal => FitTolerance::Normal,
            crate::properties::SpecFitTolerance::Infinite => FitTolerance::Infinite,
            crate::properties::SpecFitTolerance::Size(lp) => {
                // `<<length-percentage [0,∞]>>`: a `calc()` that goes below zero is
                // clamped (CSS Values 4 §10.1).
                FitTolerance::Size(match resolve_lp(lp, &ctx) {
                    LengthPercentage::Px(p) => LengthPercentage::Px(clamp_non_negative(p)),
                    LengthPercentage::Percent(p) => {
                        LengthPercentage::Percent(clamp_non_negative(p))
                    }
                    c @ LengthPercentage::Calc(_) => c,
                })
            }
        },
        Act::Initial | Act::Value(_) => FitTolerance::Normal,
    };
    s.grid_column = GridPlacement {
        start: grid_line(
            act(cascaded, Prop::GridColumnStart),
            &parent.grid_column.start,
        ),
        end: grid_line(act(cascaded, Prop::GridColumnEnd), &parent.grid_column.end),
    };
    s.grid_row = GridPlacement {
        start: grid_line(act(cascaded, Prop::GridRowStart), &parent.grid_row.start),
        end: grid_line(act(cascaded, Prop::GridRowEnd), &parent.grid_row.end),
    };
    s.justify_items = match act(cascaded, Prop::JustifyItems) {
        Act::Inherit => parent.justify_items,
        Act::Initial => AlignItems::Stretch,
        Act::Value(Value::AlignItems(v)) => *v,
        Act::Value(_) => AlignItems::Stretch,
    };
    s.justify_self = match act(cascaded, Prop::JustifySelf) {
        Act::Inherit => parent.justify_self,
        Act::Initial => None,
        Act::Value(Value::JustifySelf(v)) => *v,
        Act::Value(_) => None,
    };
    s.order = match act(cascaded, Prop::Order) {
        Act::Inherit => parent.order,
        Act::Value(Value::Order(v)) => int_value(v, &ctx).unwrap_or(0),
        Act::Initial | Act::Value(_) => 0,
    };
    s.justify_content = match act(cascaded, Prop::JustifyContent) {
        Act::Inherit => parent.justify_content,
        Act::Initial => JustifyContent::Normal,
        Act::Value(Value::JustifyContent(v)) => *v,
        Act::Value(_) => JustifyContent::Normal,
    };
    s.align_items = match act(cascaded, Prop::AlignItems) {
        Act::Inherit => parent.align_items,
        Act::Initial => AlignItems::Stretch,
        Act::Value(Value::AlignItems(v)) => *v,
        Act::Value(_) => AlignItems::Stretch,
    };
    if webkit_flex {
        s.flex_direction = match (s.webkit_box_vertical, s.webkit_flex.reverse) {
            (false, false) => FlexDirection::Row,
            (false, true) => FlexDirection::RowReverse,
            (true, false) => FlexDirection::Column,
            (true, true) => FlexDirection::ColumnReverse,
        };
        s.flex_wrap = FlexWrap::NoWrap;
        s.justify_content = s.webkit_flex.pack;
        s.align_items = s.webkit_flex.align;
    }
    s.align_self = match act(cascaded, Prop::AlignSelf) {
        Act::Inherit => parent.align_self,
        Act::Initial => None,
        Act::Value(Value::AlignSelf(v)) => *v,
        Act::Value(_) => None,
    };
    (s.overflow_x, s.overflow_y) = Overflow::computed_pair(
        axis(Prop::OverflowX, parent.overflow_x),
        axis(Prop::OverflowY, parent.overflow_y),
    );
    // Paint containment clips what is visible otherwise (CSS Containment 2 §3.4).
    s.overflow_contained = (
        s.overflow_x == Overflow::Visible,
        s.overflow_y == Overflow::Visible,
    );
    if s.has_containment(crate::Contain::PAINT) {
        if s.overflow_contained.0 {
            s.overflow_x = Overflow::Clip;
        }
        if s.overflow_contained.1 {
            s.overflow_y = Overflow::Clip;
        }
    } else {
        s.overflow_contained = (false, false);
    }
    s.overflow_anchor = match act(cascaded, Prop::OverflowAnchor) {
        Act::Inherit => parent.overflow_anchor,
        Act::Value(Value::OverflowAnchor(v)) => *v,
        Act::Initial | Act::Value(_) => true,
    };
    (s.overflow_clip_box, s.overflow_clip_margin) = match act(cascaded, Prop::OverflowClipMargin) {
        Act::Inherit => (parent.overflow_clip_box, parent.overflow_clip_margin),
        Act::Value(Value::OverflowClipMargin(b, l)) => {
            (*b, clamp_non_negative(resolve_pure_length(l, &ctx)))
        }
        _ => (OverflowClipBox::PaddingBox, 0.0),
    };
    for (side, prop) in [
        (Side::Top, Prop::Top),
        (Side::Right, Prop::Right),
        (Side::Bottom, Prop::Bottom),
        (Side::Left, Prop::Left),
    ] {
        *pick(&mut s.inset, side) = match act(cascaded, prop) {
            Act::Inherit => get(&parent.inset, side),
            Act::Initial => LengthPercentageAuto::Auto,
            Act::Value(Value::Lpa(v)) => resolve_lpa(v, &ctx),
            // CSS Anchor Positioning 1 §3.1: `anchor()` is kept as a function resolved by
            // layout; its fallback is computed now like any length-percentage (or nested
            // anchor function).
            Act::Value(Value::Anchor(a)) => {
                LengthPercentageAuto::anchor(resolve_anchor_function(a, &ctx))
            }
            // `anchor-size()` (§5.1) is likewise resolved by layout, with its fallback
            // computed now like any length-percentage.
            Act::Value(Value::AnchorSize(a)) => resolve_anchor_size(a, &ctx),
            Act::Value(_) => LengthPercentageAuto::Auto,
        };
    }

    s.background_color = match act(cascaded, Prop::BackgroundColor) {
        Act::Inherit => {
            if pextra.current_color & 1 != 0 {
                x.current_color |= 1;
                s.color
            } else if let Some(r) = &pextra.relative[0] {
                x.relative[0] = Some(r.clone());
                ColorValue::Deferred(r.clone()).resolve(s.color, dark)
            } else {
                parent.background_color
            }
        }
        Act::Initial => Color::TRANSPARENT,
        Act::Value(Value::Color(ColorValue::CurrentColor)) => {
            x.current_color |= 1;
            s.color
        }
        Act::Value(Value::Color(ColorValue::Color(c))) => *c,
        Act::Value(Value::Color(c @ ColorValue::Deferred(r))) => {
            x.relative[0] = Some(r.clone());
            c.resolve(s.color, dark)
        }
        Act::Value(_) => Color::TRANSPARENT,
    };

    // Background layers (CSS Backgrounds 3 §3): the image list sets the layer count, the other
    // lists repeat or are truncated to it.
    enum Img {
        Gradient(Gradient),
        Url(std::sync::Arc<str>),
        Set(std::sync::Arc<crate::ImageSet>),
    }
    let images: Vec<Option<Img>> = match act(cascaded, Prop::BackgroundImage) {
        Act::Inherit => {
            let mut gradients = parent.background_image.iter();
            parent
                .background_layers
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    if l.has_image {
                        gradients.next().cloned().map(Img::Gradient)
                    } else if let Some(set) = parent.background_sets.get(i).cloned().flatten() {
                        Some(Img::Set(set))
                    } else {
                        parent
                            .background_urls
                            .get(i)
                            .cloned()
                            .flatten()
                            .map(Img::Url)
                    }
                })
                .collect()
        }
        Act::Value(Value::BgImage(layers)) => layers
            .iter()
            .map(|g| {
                g.as_ref().map(|g| match g {
                    crate::background::SpecImg::Gradient(g) => {
                        Img::Gradient(g.compute(&ctx, s.color, dark))
                    }
                    crate::background::SpecImg::Url(u) => Img::Url(u.as_str().into()),
                    crate::background::SpecImg::Set(set) => {
                        Img::Set(select_image_set(set, ctx.dpr))
                    }
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    let count = images.len().max(1);
    let sizes: Vec<BackgroundSize> = match act(cascaded, Prop::BackgroundSize) {
        Act::Inherit => parent
            .background_layers
            .iter()
            .map(|l| l.size.clone())
            .collect(),
        Act::Value(Value::BgSize(v)) => v.iter().map(|z| z.compute(&ctx)).collect(),
        _ => Vec::new(),
    };
    let repeats: Vec<BackgroundRepeat> = match act(cascaded, Prop::BackgroundRepeat) {
        Act::Inherit => parent.background_layers.iter().map(|l| l.repeat).collect(),
        Act::Value(Value::BgRepeat(v)) => v.clone(),
        _ => Vec::new(),
    };
    let boxes = |p: Prop, of: fn(&BackgroundLayerStyle) -> BackgroundBox| -> Vec<BackgroundBox> {
        match act(cascaded, p) {
            Act::Inherit => parent.background_layers.iter().map(of).collect(),
            Act::Value(Value::BgBox(v)) => v.clone(),
            _ => Vec::new(),
        }
    };
    let origins = boxes(Prop::BackgroundOrigin, |l| l.origin);
    let clips = boxes(Prop::BackgroundClip, |l| l.clip);
    let attachments: Vec<BackgroundAttachment> = match act(cascaded, Prop::BackgroundAttachment) {
        Act::Inherit => parent
            .background_layers
            .iter()
            .map(|l| l.attachment)
            .collect(),
        Act::Value(Value::BgAttachment(v)) => v.clone(),
        _ => Vec::new(),
    };
    let blends: Vec<crate::BlendMode> = match act(cascaded, Prop::BackgroundBlendMode) {
        Act::Inherit => parent
            .background_layers
            .iter()
            .map(|l| l.blend_mode)
            .collect(),
        Act::Value(Value::BgBlend(v)) => v.clone(),
        _ => Vec::new(),
    };
    let axis = |p: Prop, of: fn(&BackgroundLayerStyle) -> (f32, f32)| -> Vec<(f32, f32)> {
        match act(cascaded, p) {
            Act::Inherit => parent.background_layers.iter().map(of).collect(),
            Act::Value(Value::BgPosAxis(v)) => v.iter().map(|a| a.compute(&ctx)).collect(),
            _ => Vec::new(),
        }
    };
    let xs = axis(Prop::BackgroundPositionX, |l| {
        (l.position.x_percent, l.position.x_px)
    });
    let ys = axis(Prop::BackgroundPositionY, |l| {
        (l.position.y_percent, l.position.y_px)
    });
    fn at<T: Clone>(list: &[T], i: usize, initial: T) -> T {
        if list.is_empty() {
            initial
        } else {
            list[i % list.len()].clone()
        }
    }
    s.background_layers = (0..count)
        .map(|i| {
            let (x_percent, x_px) = at(&xs, i, (0.0, 0.0));
            let (y_percent, y_px) = at(&ys, i, (0.0, 0.0));
            BackgroundLayerStyle {
                has_image: matches!(images.get(i), Some(Some(Img::Gradient(_)))),
                image_density: match images.get(i) {
                    Some(Some(Img::Set(set))) => set.chosen().map_or(1.0, |o| o.resolution),
                    _ => 1.0,
                },
                size: at(
                    &sizes,
                    i,
                    BackgroundSize::Dims(BackgroundSizeDim::Auto, BackgroundSizeDim::Auto),
                ),
                position: GradientPoint {
                    x_percent,
                    x_px,
                    y_percent,
                    y_px,
                },
                repeat: at(
                    &repeats,
                    i,
                    BackgroundRepeat {
                        x: BackgroundRepeatStyle::Repeat,
                        y: BackgroundRepeatStyle::Repeat,
                    },
                ),
                origin: at(&origins, i, BackgroundBox::PaddingBox),
                clip: at(&clips, i, BackgroundBox::BorderBox),
                attachment: at(&attachments, i, BackgroundAttachment::Scroll),
                blend_mode: at(&blends, i, crate::BlendMode::Normal),
            }
        })
        .collect();
    s.background_color_clip = at(&clips, count - 1, BackgroundBox::BorderBox);
    s.background_urls = images
        .iter()
        .map(|i| match i {
            Some(Img::Url(u)) => Some(u.clone()),
            Some(Img::Set(set)) => set.chosen().map(|o| o.url.clone()),
            _ => None,
        })
        .collect();
    s.background_sets = images
        .iter()
        .map(|i| match i {
            Some(Img::Set(set)) => Some(set.clone()),
            _ => None,
        })
        .collect();
    s.background_image = images
        .into_iter()
        .filter_map(|i| match i {
            Some(Img::Gradient(g)) => Some(g),
            _ => None,
        })
        .collect();

    let mut keywords = crate::SizeKeywords::default();
    (s.width, keywords.width) = match act(cascaded, Prop::Width) {
        Act::Inherit => (parent.width.clone(), parent.size_keywords.width.clone()),
        Act::Value(Value::Lpa(v)) => (resolve_lpa(v, &ctx), SizeKeyword::None),
        Act::Value(Value::AnchorSize(a)) => (resolve_anchor_size(a, &ctx), SizeKeyword::None),
        Act::Value(Value::Size(k)) => (LengthPercentageAuto::Auto, resolve_size_kw(k, &ctx)),
        Act::Value(Value::CalcSize(k)) => resolve_calc_size(k, &ctx),
        _ => (LengthPercentageAuto::Auto, SizeKeyword::None),
    };
    (s.height, keywords.height) = match act(cascaded, Prop::Height) {
        Act::Inherit => (parent.height.clone(), parent.size_keywords.height.clone()),
        Act::Initial => (LengthPercentageAuto::Auto, SizeKeyword::None),
        Act::Value(Value::Lpa(v)) => (resolve_lpa(v, &ctx), SizeKeyword::None),
        Act::Value(Value::AnchorSize(a)) => (resolve_anchor_size(a, &ctx), SizeKeyword::None),
        // Every keyword is stored on the block axis; the block flow applies it once the
        // content's block size is known (see `lode_layout::block`).
        Act::Value(Value::Size(k)) => (LengthPercentageAuto::Auto, resolve_size_kw(k, &ctx)),
        Act::Value(Value::CalcSize(k)) => resolve_calc_size(k, &ctx),
        _ => (LengthPercentageAuto::Auto, SizeKeyword::None),
    };

    (s.min_width, keywords.min_width) = match act(cascaded, Prop::MinWidth) {
        Act::Inherit => (
            parent.min_width.clone(),
            parent.size_keywords.min_width.clone(),
        ),
        Act::Value(Value::Lpa(v)) => (resolve_lpa(v, &ctx), SizeKeyword::None),
        Act::Value(Value::AnchorSize(a)) => (resolve_anchor_size(a, &ctx), SizeKeyword::None),
        Act::Value(Value::Size(k)) => (LengthPercentageAuto::Auto, resolve_size_kw(k, &ctx)),
        Act::Value(Value::CalcSize(k)) => resolve_calc_size(k, &ctx),
        _ => (LengthPercentageAuto::Auto, SizeKeyword::None),
    };
    (s.max_width, keywords.max_width) = match act(cascaded, Prop::MaxWidth) {
        Act::Inherit => (
            parent.max_width.clone(),
            parent.size_keywords.max_width.clone(),
        ),
        Act::Value(Value::Lpa(v)) => (resolve_lpa(v, &ctx), SizeKeyword::None),
        Act::Value(Value::AnchorSize(a)) => (resolve_anchor_size(a, &ctx), SizeKeyword::None),
        Act::Value(Value::Size(k)) => (LengthPercentageAuto::Auto, resolve_size_kw(k, &ctx)),
        Act::Value(Value::CalcSize(k)) => resolve_calc_size(k, &ctx),
        _ => (LengthPercentageAuto::Auto, SizeKeyword::None),
    };
    (s.min_height, keywords.min_height) = match act(cascaded, Prop::MinHeight) {
        Act::Inherit => (
            parent.min_height.clone(),
            parent.size_keywords.min_height.clone(),
        ),
        Act::Initial => (LengthPercentageAuto::Auto, SizeKeyword::None),
        Act::Value(Value::Lpa(v)) => (resolve_lpa(v, &ctx), SizeKeyword::None),
        Act::Value(Value::AnchorSize(a)) => (resolve_anchor_size(a, &ctx), SizeKeyword::None),
        Act::Value(Value::Size(k)) => (LengthPercentageAuto::Auto, resolve_size_kw(k, &ctx)),
        Act::Value(Value::CalcSize(k)) => resolve_calc_size(k, &ctx),
        _ => (LengthPercentageAuto::Auto, SizeKeyword::None),
    };
    (s.max_height, keywords.max_height) = match act(cascaded, Prop::MaxHeight) {
        Act::Inherit => (
            parent.max_height.clone(),
            parent.size_keywords.max_height.clone(),
        ),
        Act::Initial => (LengthPercentageAuto::Auto, SizeKeyword::None),
        Act::Value(Value::Lpa(v)) => (resolve_lpa(v, &ctx), SizeKeyword::None),
        Act::Value(Value::AnchorSize(a)) => (resolve_anchor_size(a, &ctx), SizeKeyword::None),
        Act::Value(Value::Size(k)) => (LengthPercentageAuto::Auto, resolve_size_kw(k, &ctx)),
        Act::Value(Value::CalcSize(k)) => resolve_calc_size(k, &ctx),
        _ => (LengthPercentageAuto::Auto, SizeKeyword::None),
    };
    s.size_keywords = keywords.into();
    s.box_sizing = match act(cascaded, Prop::BoxSizing) {
        Act::Inherit => parent.box_sizing,
        Act::Initial => BoxSizing::ContentBox,
        Act::Value(Value::BoxSizing(v)) => *v,
        Act::Value(_) => BoxSizing::ContentBox,
    };
    s.field_sizing = match act(cascaded, Prop::FieldSizing) {
        Act::Inherit => parent.field_sizing,
        Act::Initial => FieldSizing::Fixed,
        Act::Value(Value::FieldSizing(v)) => *v,
        Act::Value(_) => FieldSizing::Fixed,
    };
    s.box_decoration_break = match act(cascaded, Prop::BoxDecorationBreak) {
        Act::Inherit => parent.box_decoration_break,
        Act::Initial => crate::BoxDecorationBreak::Slice,
        Act::Value(Value::BoxDecorationBreak(v)) => *v,
        Act::Value(_) => crate::BoxDecorationBreak::Slice,
    };

    for side in SIDES {
        let i = side as usize;
        *pick(&mut s.margin, side) = match act(cascaded, Prop::margin(side)) {
            Act::Inherit => get(&parent.margin, side),
            Act::Initial => LengthPercentageAuto::Px(0.0),
            Act::Value(Value::Lpa(v)) => resolve_lpa(v, &ctx),
            Act::Value(Value::AnchorSize(a)) => resolve_anchor_size(a, &ctx),
            Act::Value(_) => LengthPercentageAuto::Px(0.0),
        };
        *pick(&mut s.padding, side) = match act(cascaded, Prop::padding(side)) {
            Act::Inherit => get(&parent.padding, side),
            Act::Initial => LengthPercentage::Px(0.0),
            Act::Value(Value::Lp(v)) => resolve_lp(v, &ctx),
            Act::Value(_) => LengthPercentage::Px(0.0),
        };
        *pick(&mut s.scroll_margin, side) = match act(cascaded, Prop::scroll_margin(side)) {
            Act::Inherit => get(&parent.scroll_margin, side),
            Act::Initial => 0.0,
            Act::Value(Value::Lp(v)) => resolve_scroll_margin(v, &ctx),
            Act::Value(_) => 0.0,
        };
        *pick(&mut s.scroll_padding, side) = match act(cascaded, Prop::scroll_padding(side)) {
            Act::Inherit => get(&parent.scroll_padding, side),
            Act::Initial => LengthPercentageAuto::Auto,
            Act::Value(Value::Lpa(v)) => resolve_scroll_padding(v, &ctx),
            Act::Value(_) => LengthPercentageAuto::Auto,
        };
        let style = match act(cascaded, Prop::border_style(side)) {
            Act::Inherit => get(&parent.border_style, side),
            Act::Initial => BorderStyle::None,
            Act::Value(Value::BorderStyle(v)) => *v,
            Act::Value(_) => BorderStyle::None,
        };
        *pick(&mut s.border_style, side) = style;
        let raw = match act(cascaded, Prop::border_width(side)) {
            Act::Inherit => pextra.raw_border_width[i],
            Act::Initial => MEDIUM_BORDER_WIDTH,
            Act::Value(Value::BorderWidth(l)) => resolve_border_width(l, &ctx),
            Act::Value(_) => MEDIUM_BORDER_WIDTH,
        };
        // The computed value is snapped as a line width (CSS Backgrounds 3 §3.3), so layout
        // uses the width that paint draws.
        let raw = crate::snap_line_width(clamp_non_negative(raw), ctx.dpr);
        x.raw_border_width[i] = raw;
        *pick(&mut s.border_width, side) = if style.paints() { raw } else { 0.0 };
        let bit = 1u8 << (i + 1);
        *pick(&mut s.border_color, side) = match act(cascaded, Prop::border_color(side)) {
            Act::Inherit => {
                if pextra.current_color & bit != 0 {
                    x.current_color |= bit;
                    s.color
                } else if let Some(r) = &pextra.relative[i + 1] {
                    x.relative[i + 1] = Some(r.clone());
                    ColorValue::Deferred(r.clone()).resolve(s.color, dark)
                } else {
                    get(&parent.border_color, side)
                }
            }
            Act::Initial | Act::Value(Value::Color(ColorValue::CurrentColor)) => {
                x.current_color |= bit;
                s.color
            }
            Act::Value(Value::Color(ColorValue::Color(c))) => *c,
            Act::Value(Value::Color(c @ ColorValue::Deferred(r))) => {
                x.relative[i + 1] = Some(r.clone());
                c.resolve(s.color, dark)
            }
            Act::Value(_) => s.color,
        };
    }
    s.outline_width = match act(cascaded, Prop::OutlineWidth) {
        Act::Inherit => parent.outline_width,
        Act::Initial => crate::snap_line_width(MEDIUM_BORDER_WIDTH, ctx.dpr),
        Act::Value(Value::BorderWidth(l)) => {
            crate::snap_line_width(clamp_non_negative(resolve_border_width(l, &ctx)), ctx.dpr)
        }
        Act::Value(_) => crate::snap_line_width(MEDIUM_BORDER_WIDTH, ctx.dpr),
    };
    s.outline_style = match act(cascaded, Prop::OutlineStyle) {
        Act::Inherit => parent.outline_style,
        Act::Initial => BorderStyle::None,
        Act::Value(Value::BorderStyle(v)) => *v,
        Act::Value(_) => BorderStyle::None,
    };
    s.outline_color = match act(cascaded, Prop::OutlineColor) {
        Act::Inherit => parent.outline_color,
        Act::Initial => s.color,
        Act::Value(Value::Color(c)) => c.resolve(s.color, dark),
        Act::Value(_) => s.color,
    };
    s.outline_offset = match act(cascaded, Prop::OutlineOffset) {
        Act::Inherit => parent.outline_offset,
        Act::Value(Value::BorderWidth(l)) => clamp_length(resolve_border_width(l, &ctx)),
        _ => 0.0,
    };
    s.border_image = compute_border_image(cascaded, parent, &ctx, s.color, dark).into();
    s.box_shadow = match act(cascaded, Prop::BoxShadow) {
        Act::Inherit => parent.box_shadow.clone(),
        Act::Value(Value::BoxShadow(list)) => {
            let px = |l: &Lp| match l {
                Lp::Len(l) => l.resolve(&ctx),
                Lp::Percent(_) => 0.0,
                Lp::Calc(c) => calc_px(c, &ctx, 0.0),
            };
            list.iter()
                .map(|sh| BoxShadow {
                    offset_x: clamp_length(px(&sh.x)),
                    offset_y: clamp_length(px(&sh.y)),
                    blur: clamp_non_negative(px(&sh.blur)),
                    spread: clamp_length(px(&sh.spread)),
                    color: match &sh.color {
                        ColorValue::Color(c) => Some(*c),
                        ColorValue::CurrentColor => None,
                        c @ ColorValue::Deferred(_) => Some(c.resolve(s.color, dark)),
                    },
                    inset: sh.inset,
                })
                .collect()
        }
        Act::Initial | Act::Value(_) => Vec::new(),
    };
    s.text_shadow = match act(cascaded, Prop::TextShadow) {
        Act::Inherit => parent.text_shadow.clone(),
        Act::Value(Value::TextShadow(list)) => {
            let px = |l: &Lp| match l {
                Lp::Len(l) => l.resolve(&ctx),
                Lp::Percent(_) => 0.0,
                Lp::Calc(c) => calc_px(c, &ctx, 0.0),
            };
            list.iter()
                .map(|sh| TextShadow {
                    offset_x: clamp_length(px(&sh.x)),
                    offset_y: clamp_length(px(&sh.y)),
                    blur: clamp_non_negative(px(&sh.blur)),
                    color: match &sh.color {
                        ColorValue::Color(c) => Some(*c),
                        ColorValue::CurrentColor => None,
                        c @ ColorValue::Deferred(_) => Some(c.resolve(s.color, dark)),
                    },
                })
                .collect()
        }
        Act::Initial | Act::Value(_) => Vec::new(),
    };
    let length = |l: &Lp| match l {
        Lp::Len(l) => l.resolve(&ctx),
        Lp::Percent(_) => 0.0,
        Lp::Calc(c) => calc_px(c, &ctx, 0.0),
    };
    s.transform = match act(cascaded, Prop::Transform) {
        Act::Inherit => parent.transform.clone(),
        Act::Value(Value::Transform(list)) => list
            .iter()
            .map(|f| match f {
                SpecFn::Matrix(m) => TransformFunction::Matrix(*m),
                SpecFn::Translate(x, y) => {
                    TransformFunction::Translate(resolve_lp(x, &ctx), resolve_lp(y, &ctx))
                }
                SpecFn::Scale(x, y) => TransformFunction::Scale(*x, *y),
                SpecFn::Rotate(a) => TransformFunction::Rotate(*a),
                SpecFn::Skew(x, y) => TransformFunction::Skew(*x, *y),
                SpecFn::Matrix3d(m) => TransformFunction::Matrix3d(*m),
                SpecFn::TranslateZ(z) => TransformFunction::Matrix3d(
                    crate::transform::translate_z_matrix(clamp_length(length(z))),
                ),
                SpecFn::Perspective(d) => TransformFunction::Matrix3d(
                    crate::transform::perspective_matrix(clamp_length(length(d))),
                ),
            })
            .collect(),
        Act::Initial | Act::Value(_) => Vec::new(),
    };
    let translate = match act(cascaded, Prop::Translate) {
        Act::Inherit => parent.translate().cloned(),
        Act::Value(Value::Translate(t)) => t.as_ref().map(|t| crate::Translate {
            x: resolve_lp(&t.0, &ctx),
            y: resolve_lp(&t.1, &ctx),
            z: clamp_length(t.2.resolve(&ctx)),
        }),
        Act::Initial | Act::Value(_) => None,
    };
    let rotate = match act(cascaded, Prop::Rotate) {
        Act::Inherit => parent.rotate(),
        Act::Value(Value::Rotate(r)) => *r,
        Act::Initial | Act::Value(_) => None,
    };
    let scale = match act(cascaded, Prop::Scale) {
        Act::Inherit => parent.scale(),
        Act::Value(Value::Scale(v)) => v
            .as_ref()
            .map(|a| std::array::from_fn(|i| a[i].resolve(&ctx))),
        Act::Initial | Act::Value(_) => None,
    };
    s.individual_transforms = None;
    if translate.is_some() || rotate.is_some() || scale.is_some() {
        s.individual_transforms = Some(Arc::new(crate::IndividualTransforms {
            translate,
            rotate,
            scale,
        }));
    }
    s.transform_origin = match act(cascaded, Prop::TransformOrigin) {
        Act::Inherit => parent.transform_origin.clone(),
        Act::Value(Value::TransformOrigin(x, y)) => TransformOrigin {
            x: resolve_lp(x, &ctx),
            y: resolve_lp(y, &ctx),
        },
        Act::Initial | Act::Value(_) => TransformOrigin::CENTER,
    };
    s.perspective = match act(cascaded, Prop::Perspective) {
        Act::Inherit => parent.perspective,
        Act::Value(Value::Perspective(Some(d))) => Some(clamp_length(d.resolve(&ctx)).max(1.0)),
        Act::Initial | Act::Value(_) => None,
    };
    s.perspective_origin = match act(cascaded, Prop::PerspectiveOrigin) {
        Act::Inherit => parent.perspective_origin.clone(),
        Act::Value(Value::PerspectiveOrigin(x, y)) => TransformOrigin {
            x: resolve_lp(x, &ctx),
            y: resolve_lp(y, &ctx),
        },
        Act::Initial | Act::Value(_) => TransformOrigin::CENTER,
    };
    s.mix_blend_mode = match act(cascaded, Prop::MixBlendMode) {
        Act::Inherit => parent.mix_blend_mode,
        Act::Value(Value::MixBlendMode(m)) => *m,
        Act::Initial | Act::Value(_) => BlendMode::Normal,
    };
    s.object_fit = match act(cascaded, Prop::ObjectFit) {
        Act::Inherit => parent.object_fit,
        Act::Value(Value::ObjectFit(v)) => *v,
        Act::Initial | Act::Value(_) => ObjectFit::Fill,
    };
    s.object_position = match act(cascaded, Prop::ObjectPosition) {
        Act::Inherit => parent.object_position,
        Act::Value(Value::ObjectPosition(p)) => {
            let (x_percent, x_px) = p.x.compute(&ctx);
            let (y_percent, y_px) = p.y.compute(&ctx);
            GradientPoint {
                x_percent,
                x_px,
                y_percent,
                y_px,
            }
        }
        Act::Initial | Act::Value(_) => GradientPoint::CENTER,
    };
    s.object_view_box = match act(cascaded, Prop::ObjectViewBox) {
        Act::Inherit => (*parent.object_view_box).clone(),
        Act::Value(Value::ObjectViewBox(Some(v))) => Some(resolve_view_box(v, &ctx)),
        Act::Initial | Act::Value(_) => None,
    }
    .into();
    s.image_rendering = match act(cascaded, Prop::ImageRendering) {
        Act::Inherit => parent.image_rendering,
        Act::Value(Value::ImageRendering(v)) => *v,
        Act::Initial | Act::Value(_) => ImageRendering::Auto,
    };
    s.image_orientation = match act(cascaded, Prop::ImageOrientation) {
        Act::Inherit => parent.image_orientation,
        Act::Value(Value::ImageOrientation(v)) => *v,
        Act::Initial | Act::Value(_) => ImageOrientation::FromImage,
    };
    s.isolate = match act(cascaded, Prop::Isolation) {
        Act::Inherit => parent.isolate,
        Act::Value(Value::Isolation(v)) => *v,
        Act::Initial | Act::Value(_) => false,
    };
    s.backface_hidden = match act(cascaded, Prop::BackfaceVisibility) {
        Act::Inherit => parent.backface_hidden,
        Act::Value(Value::BackfaceVisibility(v)) => *v,
        Act::Initial | Act::Value(_) => false,
    };
    s.transform_style = match act(cascaded, Prop::TransformStyle) {
        Act::Inherit => parent.transform_style,
        Act::Value(Value::TransformStyle(v)) => *v,
        Act::Initial | Act::Value(_) => crate::TransformStyle::Flat,
    };
    s.will_change = match act(cascaded, Prop::WillChange) {
        Act::Inherit => (*parent.will_change).clone(),
        Act::Value(Value::WillChange(v)) => v.clone(),
        Act::Initial | Act::Value(_) => Vec::new(),
    }
    .into();
    s.container_type = match act(cascaded, Prop::ContainerType) {
        Act::Inherit => parent.container_type,
        Act::Value(Value::ContainerType(t)) => *t,
        Act::Initial | Act::Value(_) => crate::ContainerType::Normal,
    };
    s.container_name = match act(cascaded, Prop::ContainerName) {
        Act::Inherit => (*parent.container_name).clone(),
        Act::Value(Value::ContainerName(n)) => n.clone(),
        Act::Initial | Act::Value(_) => Vec::new(),
    }
    .into();
    (s.aspect_ratio, s.aspect_ratio_auto, s.aspect_ratio_terms) =
        match act(cascaded, Prop::AspectRatio) {
            Act::Inherit => (
                parent.aspect_ratio,
                parent.aspect_ratio_auto,
                parent.aspect_ratio_terms,
            ),
            Act::Value(Value::AspectRatio(Some(r), auto)) => {
                match crate::aspect::resolve_ratio(r, &ctx) {
                    Some(r) => (Some(r.value), *auto, r.terms),
                    None => (None, false, [0.0, 1.0]),
                }
            }
            Act::Initial | Act::Value(_) => (None, false, [0.0, 1.0]),
        };
    let resolve_filters = |list: &[SpecFilter]| {
        let px = |l: &Lp| match l {
            Lp::Len(l) => l.resolve(&ctx),
            Lp::Percent(_) => 0.0,
            Lp::Calc(c) => calc_px(c, &ctx, 0.0),
        };
        let own_color = s.color;
        list.iter()
            .map(|f| match f {
                SpecFilter::Plain(f) => *f,
                SpecFilter::Amount { kind, max, value } => {
                    kind.make(clamp_to(value.resolve(&ctx), 0.0, *max))
                }
                SpecFilter::Blur(b) => FilterFunction::Blur(clamp_non_negative(px(b))),
                SpecFilter::DropShadow { color, x, y, blur } => FilterFunction::DropShadow {
                    offset_x: clamp_length(px(x)),
                    offset_y: clamp_length(px(y)),
                    blur: clamp_non_negative(px(blur)),
                    color: match color {
                        ColorValue::Color(c) => Some(*c),
                        ColorValue::CurrentColor => None,
                        c @ ColorValue::Deferred(_) => Some(c.resolve(own_color, dark)),
                    },
                },
            })
            .collect()
    };
    s.filter = match act(cascaded, Prop::Filter) {
        Act::Inherit => (*parent.filter).clone(),
        Act::Value(Value::Filter(list)) => resolve_filters(list),
        Act::Initial | Act::Value(_) => Vec::new(),
    }
    .into();
    s.backdrop_filter = match act(cascaded, Prop::BackdropFilter) {
        Act::Inherit => (*parent.backdrop_filter).clone(),
        Act::Value(Value::Filter(list)) => resolve_filters(list),
        Act::Initial | Act::Value(_) => Vec::new(),
    }
    .into();
    s.mask = compute_mask(cascaded, parent, &ctx, s.color, dark).into();
    s.mask_border = compute_mask_border(cascaded, parent, &ctx, s.color, dark).into();
    s.clip = match act(cascaded, Prop::Clip) {
        Act::Inherit => parent.clip,
        Act::Value(Value::Clip(Some(sides))) => Some(std::array::from_fn(|i| {
            sides[i].as_ref().map(|l| match resolve_lp(l, &ctx) {
                LengthPercentage::Px(v) => v,
                _ => 0.0,
            })
        })),
        _ => None,
    };
    s.clip_path = match act(cascaded, Prop::ClipPath) {
        Act::Inherit => parent.clip_path.clone(),
        Act::Value(Value::ClipPath(Some(c))) => Some(Arc::new(resolve_clip_path(c, &ctx))),
        Act::Initial | Act::Value(_) => None,
    };
    s.shape_outside = match act(cascaded, Prop::ShapeOutside) {
        Act::Inherit => parent.shape_outside.clone(),
        Act::Value(Value::ShapeOutside(Some(c))) => {
            Some(Arc::new(resolve_shape_outside(c, &ctx, s.color, dark)))
        }
        Act::Initial | Act::Value(_) => None,
    };
    s.shape_image_threshold = match act(cascaded, Prop::ShapeImageThreshold) {
        Act::Inherit => parent.shape_image_threshold,
        Act::Value(Value::Number(v)) => clamp_to(v.resolve(&ctx), 0.0, 1.0),
        Act::Initial | Act::Value(_) => 0.0,
    };
    s.shape_margin = match act(cascaded, Prop::ShapeMargin) {
        Act::Inherit => parent.shape_margin.clone(),
        Act::Value(Value::Lp(v)) => match resolve_lp(v, &ctx) {
            LengthPercentage::Px(p) => LengthPercentage::Px(clamp_non_negative(p)),
            LengthPercentage::Percent(p) => LengthPercentage::Percent(clamp_non_negative(p)),
            c => c,
        },
        Act::Initial | Act::Value(_) => LengthPercentage::Px(0.0),
    };
    let corners = [
        &mut s.border_radius.top_left,
        &mut s.border_radius.top_right,
        &mut s.border_radius.bottom_right,
        &mut s.border_radius.bottom_left,
    ];
    for (corner, p) in corners.into_iter().zip(CORNER_PROPS) {
        *corner = match act(cascaded, p) {
            Act::Value(Value::Radius(h, v)) => CornerRadius {
                horizontal: resolve_radius(h, &ctx),
                vertical: resolve_radius(v, &ctx),
            },
            // Not inherited: `inherit` takes the parent's, everything else the initial value.
            Act::Inherit => match p {
                Prop::BorderTopLeftRadius => parent.border_radius.top_left.clone(),
                Prop::BorderTopRightRadius => parent.border_radius.top_right.clone(),
                Prop::BorderBottomRightRadius => parent.border_radius.bottom_right.clone(),
                _ => parent.border_radius.bottom_left.clone(),
            },
            _ => CornerRadius::ZERO,
        };
    }
    let shapes = [
        &mut s.corner_shape.top_left,
        &mut s.corner_shape.top_right,
        &mut s.corner_shape.bottom_right,
        &mut s.corner_shape.bottom_left,
    ];
    for (corner, p) in shapes.into_iter().zip(CORNER_SHAPE_PROPS) {
        *corner = match act(cascaded, p) {
            Act::Value(Value::CornerShape(v)) => *v,
            // Not inherited: `inherit` takes the parent's, everything else the initial value.
            Act::Inherit => match p {
                Prop::CornerTopLeftShape => parent.corner_shape.top_left,
                Prop::CornerTopRightShape => parent.corner_shape.top_right,
                Prop::CornerBottomRightShape => parent.corner_shape.bottom_right,
                _ => parent.corner_shape.bottom_left,
            },
            _ => crate::CornerShape::ROUND,
        };
    }
    s.text_overflow = match act(cascaded, Prop::TextOverflow) {
        Act::Inherit => (*parent.text_overflow).clone(),
        Act::Value(Value::TextOverflow(v)) => v.clone(),
        Act::Initial | Act::Value(_) => TextOverflow::Clip,
    }
    .into();
    s.scrollbar_width = match act(cascaded, Prop::ScrollbarWidth) {
        Act::Inherit => parent.scrollbar_width,
        Act::Value(Value::ScrollbarWidth(v)) => *v,
        Act::Initial | Act::Value(_) => ScrollbarWidth::Auto,
    };
    s.scrollbar_gutter = match act(cascaded, Prop::ScrollbarGutter) {
        Act::Inherit => parent.scrollbar_gutter,
        Act::Value(Value::ScrollbarGutter(v)) => *v,
        Act::Initial | Act::Value(_) => ScrollbarGutter::Auto,
    };
    s.scrollbar_color = match act(cascaded, Prop::ScrollbarColor) {
        Act::Inherit => parent.scrollbar_color,
        Act::Initial => ScrollbarColor::Auto,
        Act::Value(Value::ScrollbarColor(pair)) => match pair {
            None => ScrollbarColor::Auto,
            Some((thumb, track)) => {
                let resolve = |c: &ColorValue| c.resolve(s.color, dark);
                ScrollbarColor::Colors {
                    thumb: resolve(thumb),
                    track: resolve(track),
                }
            }
        },
        Act::Value(_) => parent.scrollbar_color,
    };
    s.content = match act(cascaded, Prop::Content) {
        Act::Inherit => parent.content.clone(),
        Act::Value(Value::Content(c)) => c.as_ref().map(|items| {
            let items: Vec<crate::ContentItem> = items
                .iter()
                .map(|item| match item {
                    crate::content::SpecContentItem::Image(url) => {
                        crate::ContentItem::Image(url.clone())
                    }
                    crate::content::SpecContentItem::ImageSet(set) => {
                        crate::ContentItem::ImageSet(select_image_set(set, ctx.dpr))
                    }
                    crate::content::SpecContentItem::Gradient(g) => {
                        crate::ContentItem::Gradient(Arc::new(g.compute(&ctx, s.color, dark)))
                    }
                    crate::content::SpecContentItem::Text(t) => crate::ContentItem::Text(t.clone()),
                    crate::content::SpecContentItem::Counter { name, style } => {
                        crate::ContentItem::Counter {
                            name: name.clone(),
                            style: style.clone(),
                        }
                    }
                    crate::content::SpecContentItem::Counters {
                        name,
                        separator,
                        style,
                    } => crate::ContentItem::Counters {
                        name: name.clone(),
                        separator: separator.clone(),
                        style: style.clone(),
                    },
                    crate::content::SpecContentItem::Attr(n) => crate::ContentItem::Attr(n.clone()),
                    crate::content::SpecContentItem::OpenQuote => crate::ContentItem::OpenQuote,
                    crate::content::SpecContentItem::CloseQuote => crate::ContentItem::CloseQuote,
                    crate::content::SpecContentItem::NoOpenQuote => crate::ContentItem::NoOpenQuote,
                    crate::content::SpecContentItem::NoCloseQuote => {
                        crate::ContentItem::NoCloseQuote
                    }
                })
                .collect();
            Arc::from(items)
        }),
        Act::Initial | Act::Value(_) => None,
    };
    let counter_ops = |p: Prop, from: &Vec<crate::CounterOp>| match act(cascaded, p) {
        Act::Inherit => from.clone(),
        Act::Value(Value::CounterOps(v)) => v
            .iter()
            .map(|o| crate::CounterOp {
                name: o.name.clone(),
                value: o.value.as_ref().map(|n| int_value(n, &ctx).unwrap_or(0)),
                reversed: o.reversed,
            })
            .collect(),
        Act::Initial | Act::Value(_) => Vec::new(),
    };
    s.counter_reset = counter_ops(Prop::CounterReset, &parent.counter_reset).into();
    s.counter_increment = counter_ops(Prop::CounterIncrement, &parent.counter_increment).into();
    s.counter_set = counter_ops(Prop::CounterSet, &parent.counter_set).into();
    s.quotes = match act(cascaded, Prop::Quotes) {
        Act::Inherit => parent.quotes.clone(),
        Act::Value(Value::Quotes(q)) => q.clone(),
        Act::Initial | Act::Value(_) => crate::Quotes::Auto,
    };
    x
}

/// (importance level, element-attached, layer key, specificity, inverted scope proximity, sheet, rule, declaration
/// index): Cascade 5 §6.1 order. Element-attached styles (the `style` attribute) beat layers.
/// The first field is [`importance_level`] times 256 plus the order of the trees within it.
type CascadeKey = (u16, bool, u32, Specificity, u32, usize, usize, usize);

fn importance_level(origin: Origin, important: bool) -> u8 {
    match (origin, important) {
        (Origin::UserAgent, false) => 0,
        (Origin::Author, false) => 1,
        (Origin::Author, true) => 2,
        (Origin::UserAgent, true) => 3,
    }
}

/// Total bytes of generated `content` text over a document (each box is also capped at
/// [`MAX_CONTENT_BYTES`](crate::MAX_CONTENT_BYTES)): pseudo-elements beyond it generate no box.
/// Bounds the text layout has to process however many elements a page styles.
pub(crate) const MAX_GENERATED_BYTES: usize = 4 << 20;

/// What a computed `content` item (`counter()`, `attr()`, a quote) is charged against
/// [`MAX_GENERATED_BYTES`].
const DYNAMIC_ITEM_COST: usize = 32;

/// The charge of one `content` item against [`MAX_GENERATED_BYTES`]: static text by its
/// length, every computed item (counter, attribute, quote) a flat amount, as its text is only
/// known at box generation.
fn content_cost(i: &crate::ContentItem) -> usize {
    match i {
        crate::ContentItem::Text(t) | crate::ContentItem::Image(t) => t.len(),
        crate::ContentItem::ImageSet(set) => set.bytes(),
        _ => DYNAMIC_ITEM_COST,
    }
}

/// The properties that apply to `::marker` (CSS Pseudo-Elements 4 §4.4, CSS Lists 3 §3.1) among
/// the supported ones. `direction` and `unicode-bidi` are not supported properties. Custom
/// properties always apply.
const MARKER_PROPS: [Prop; 71] = [
    Prop::Display,
    Prop::Color,
    Prop::Visibility,
    Prop::PointerEvents,
    Prop::FontSize,
    Prop::FontWeight,
    Prop::FontStyle,
    Prop::FontPalette,
    Prop::FontVariantCaps,
    Prop::FontVariantAlternates,
    Prop::FontVariantLigatures,
    Prop::FontVariantNumeric,
    Prop::FontVariantEastAsian,
    Prop::FontVariantPosition,
    Prop::FontVariantEmoji,
    Prop::FontFeatureSettings,
    Prop::FontKerning,
    Prop::FontStretch,
    Prop::FontOpticalSizing,
    Prop::FontVariationSettings,
    Prop::FontSizeAdjust,
    Prop::FontSynthesisWeight,
    Prop::FontSynthesisStyle,
    Prop::FontSynthesisSmallCaps,
    Prop::FontSynthesisPosition,
    Prop::FontFamily,
    Prop::LineHeight,
    Prop::WhiteSpaceCollapse,
    Prop::TextWrapMode,
    Prop::TextWrapStyle,
    Prop::WhiteSpaceTrim,
    Prop::TextTransform,
    Prop::LetterSpacing,
    Prop::WordSpacing,
    Prop::TextCombineUpright,
    Prop::TextEmphasisColor,
    Prop::TextEmphasisPosition,
    Prop::TextEmphasisStyle,
    Prop::TextShadow,
    Prop::Hyphens,
    Prop::LineBreak,
    Prop::OverflowWrap,
    Prop::TabSize,
    Prop::WordBreak,
    Prop::TextDecorationSkipInk,
    Prop::WebkitTextFillColor,
    Prop::WebkitTextStrokeWidth,
    Prop::WebkitTextStrokeColor,
    Prop::PaintOrder,
    Prop::UnicodeBidi,
    Prop::Direction,
    Prop::Content,
    Prop::Quotes,
    Prop::Cursor,
    // The animation and transition properties apply too (CSS Pseudo-Elements 4 §4.4).
    Prop::AnimationName,
    Prop::AnimationDuration,
    Prop::AnimationTimingFunction,
    Prop::AnimationDelay,
    Prop::AnimationIterationCount,
    Prop::AnimationDirection,
    Prop::AnimationFillMode,
    Prop::AnimationPlayState,
    Prop::AnimationComposition,
    Prop::AnimationRangeStart,
    Prop::AnimationRangeEnd,
    Prop::AnimationTimeline,
    Prop::TransitionProperty,
    Prop::TransitionDuration,
    Prop::TransitionTimingFunction,
    Prop::TransitionDelay,
    Prop::TransitionBehavior,
];

/// A marker can be suppressed but cannot become an arbitrary layout box.
/// Apply the same restriction to starting styles and ordinary rules.
fn restrict_marker_display(pc: &mut Cascaded) {
    if !matches!(
        act(pc, Prop::Display),
        Act::Value(Value::Display(Display::None))
    ) {
        pc[Prop::Display as usize] = None;
    }
}

/// The properties that apply to `::first-letter` (CSS Pseudo-Elements 4 §2.2) among the supported
/// ones: the font properties, `color`, the background, margin, padding, border and border-image
/// properties, `text-decoration`, `text-decoration-skip-ink`, `text-shadow`, `vertical-align`,
/// `text-transform`, `line-height`, `letter-spacing`, `word-spacing`, `initial-letter` and
/// `float` (CSS Pseudo-Elements 4 §2.2; a floated letter becomes a block-level float).
pub(crate) const FIRST_LETTER_PROPS: [Prop; 75] = [
    Prop::Color,
    Prop::FontSize,
    Prop::FontWeight,
    Prop::FontStyle,
    Prop::FontPalette,
    Prop::FontVariantCaps,
    Prop::FontVariantAlternates,
    Prop::FontVariantLigatures,
    Prop::FontVariantNumeric,
    Prop::FontVariantEmoji,
    Prop::FontFeatureSettings,
    Prop::FontKerning,
    Prop::FontStretch,
    Prop::FontOpticalSizing,
    Prop::FontVariationSettings,
    Prop::FontSizeAdjust,
    Prop::FontSynthesisWeight,
    Prop::FontSynthesisStyle,
    Prop::FontSynthesisSmallCaps,
    Prop::FontSynthesisPosition,
    Prop::FontFamily,
    Prop::LineHeight,
    Prop::TextTransform,
    Prop::LetterSpacing,
    Prop::WordSpacing,
    Prop::TextShadow,
    Prop::TextDecorationLine,
    Prop::TextDecorationColor,
    Prop::TextDecorationStyle,
    Prop::TextDecorationThickness,
    Prop::TextUnderlineOffset,
    Prop::TextUnderlinePosition,
    Prop::TextDecorationSkipInk,
    Prop::VerticalAlign,
    Prop::BackgroundColor,
    Prop::BackgroundImage,
    Prop::BackgroundSize,
    Prop::BackgroundRepeat,
    Prop::BackgroundOrigin,
    Prop::BackgroundClip,
    Prop::BackgroundAttachment,
    Prop::BackgroundBlendMode,
    Prop::BackgroundPositionX,
    Prop::BackgroundPositionY,
    Prop::MarginTop,
    Prop::MarginRight,
    Prop::MarginBottom,
    Prop::MarginLeft,
    Prop::PaddingTop,
    Prop::PaddingRight,
    Prop::PaddingBottom,
    Prop::PaddingLeft,
    Prop::BorderTopWidth,
    Prop::BorderRightWidth,
    Prop::BorderBottomWidth,
    Prop::BorderLeftWidth,
    Prop::BorderTopStyle,
    Prop::BorderRightStyle,
    Prop::BorderBottomStyle,
    Prop::BorderLeftStyle,
    Prop::BorderTopColor,
    Prop::BorderRightColor,
    Prop::BorderBottomColor,
    Prop::BorderLeftColor,
    Prop::BorderTopLeftRadius,
    Prop::BorderTopRightRadius,
    Prop::BorderBottomRightRadius,
    Prop::BorderBottomLeftRadius,
    Prop::BorderImageSource,
    Prop::BorderImageSlice,
    Prop::BorderImageWidth,
    Prop::BorderImageOutset,
    Prop::BorderImageRepeat,
    Prop::InitialLetter,
    Prop::Float,
];

/// The first-line property set also applies to placeholder text. The
/// placeholder additionally accepts opacity. A first-line wrapper has no
/// separate vertical alignment relative to the line it defines.
pub(crate) const FIRST_LINE_PROPS: [Prop; 42] = [
    Prop::Color,
    Prop::FontSize,
    Prop::FontWeight,
    Prop::FontStyle,
    Prop::FontPalette,
    Prop::FontVariantCaps,
    Prop::FontVariantAlternates,
    Prop::FontVariantLigatures,
    Prop::FontVariantNumeric,
    Prop::FontVariantEmoji,
    Prop::FontFeatureSettings,
    Prop::FontKerning,
    Prop::FontStretch,
    Prop::FontOpticalSizing,
    Prop::FontVariationSettings,
    Prop::FontSizeAdjust,
    Prop::FontSynthesisWeight,
    Prop::FontSynthesisStyle,
    Prop::FontSynthesisSmallCaps,
    Prop::FontSynthesisPosition,
    Prop::FontFamily,
    Prop::LineHeight,
    Prop::TextTransform,
    Prop::LetterSpacing,
    Prop::WordSpacing,
    Prop::TextShadow,
    Prop::TextDecorationLine,
    Prop::TextDecorationColor,
    Prop::TextDecorationStyle,
    Prop::TextDecorationThickness,
    Prop::TextUnderlineOffset,
    Prop::TextDecorationSkipInk,
    Prop::BackgroundColor,
    Prop::BackgroundImage,
    Prop::BackgroundPositionX,
    Prop::BackgroundPositionY,
    Prop::BackgroundRepeat,
    Prop::BackgroundSize,
    Prop::BackgroundOrigin,
    Prop::BackgroundClip,
    Prop::BackgroundAttachment,
    Prop::BackgroundBlendMode,
];

/// Most first-line styles computed for the descendants of one block with `::first-line` rules
/// (the elements of its subtree in tree order, the block itself included); later elements are
/// styled as usual on the first line.
const MAX_FIRST_LINE_PER_ROOT: usize = 1024;
/// Most first-line styles computed in one document.
const MAX_FIRST_LINE_TOTAL: usize = 16_384;

/// The first-line context of an element: its first-line style (see
/// [`StyledDocument::first_line`]) and what its descendants need to derive theirs.
struct FirstLineFrame {
    style: ComputedStyle,
    extra: Extra,
    /// The declared `::first-line` properties of the nearest block with rules; a block inside
    /// it that continues the first line applies them to its own style.
    decls: std::rc::Rc<Cascaded>,
    /// Index into the per-root counters.
    root: usize,
}

/// Whether `d` is a block container that `::first-letter` and `::first-line` apply to.
fn is_block_container(d: Display) -> bool {
    matches!(
        d,
        Display::Block
            | Display::ListItem
            | Display::FlowRootListItem
            | Display::FlowRoot
            | Display::InlineBlock
            | Display::TableCell
            | Display::TableCaption
    )
}

/// The declarations an element's presentational attributes stand for. `<img>`, `<iframe>`,
/// `<canvas>` and `<video>` `width` and `height` are mapped (an HTML dimension: digits with an
/// optional fraction, then an optional `%`; anything else is ignored, as are a zero or negative
/// value and a number too large to be a length), and the size of form controls: a text field's
/// `size` (default 20)
/// and a `textarea`'s `cols` (default 20) and `rows` (default 2) are `contain-intrinsic-size`, in
/// characters and lines instead of px; layout multiplies them with the measures of the font.
/// A list box `select` (`multiple`, or `size` above 1; HTML §4.10.7) gets `line-height: 1.275`
/// (an option of the default font is 17px high), the height of its rows and the borders, and
/// `padding: 0 2px`, where its rows are
/// [`lode_dom::forms::select_display_size`] (N, or 4 with `multiple`, capped at 1000).
/// Values are positive integers (zero and garbage fall back to the default) and
/// are capped at [`MAX_CONTROL_COLS`] / [`MAX_CONTROL_ROWS`].
///
/// Table attributes (HTML §15.3.8): `<table cellspacing>` is `border-spacing`, `<table cellpadding>`
/// is the padding of the `td`/`th` cells whose nearest `table` ancestor it is (read by walking up
/// from the cell), and `width`/`height` of `table`, `td` and `th` (and `width` of `col`) are
/// dimensions like those of `<img>`. `cellspacing` and `cellpadding` are non-negative integers
/// (leading digits, at most [`MAX_TABLE_ATTR`] px). `bgcolor`, `align` and the like are in
/// [`crate::legacy_html`].
///
/// Returned as the CSS text of the declarations (parsed by [`presentational_hints`]): style
/// sharing compares it byte for byte.
/// The root element has the text colour of its colour scheme, and the scheme that the first
/// `<meta name="color-scheme">` with a valid one names (CSS Color Adjust 1 §2.1).
fn root_hints(doc: &lode_dom::Document, root: lode_dom::NodeId, css: &mut String) {
    css.push_str("color:initial;");
    let head = doc.children(root).find(|&n| doc.is_element(n, "head"));
    let schemes = head.into_iter().flat_map(|h| doc.children(h));
    let scheme = schemes.filter_map(|n| color_scheme_meta(doc, n)).find(|v| {
        // Nothing but the names of schemes comes into the declarations.
        v.len() <= 256
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" \t\n\r\x0c-_".contains(&b))
            && !presentational_hints(&format!("color-scheme:{v}")).is_empty()
    });
    if let Some(scheme) = scheme {
        css.push_str(&format!("color-scheme:{scheme};"));
    }
}

/// The `content` of `node` if it is a `<meta name="color-scheme">`.
pub fn color_scheme_meta(doc: &lode_dom::Document, node: lode_dom::NodeId) -> Option<&str> {
    let e = doc.element(node).filter(|e| e.name == "meta")?;
    let name = e.attr("name")?;
    (doc.is_element(node, "meta") && name.trim_ascii().eq_ignore_ascii_case("color-scheme"))
        .then(|| e.attr("content").unwrap_or_default())
}

/// Whether `v` is a bounded, harmless CSS text subset: ASCII alphanumerics and `punct`,
/// without comment delimiters that could comment out following declarations in the shared
/// presentational hint string.
fn safe_css_text(v: &str, punct: &str) -> bool {
    !v.is_empty()
        && v.len() <= 256
        && !v.contains("/*")
        && !v.contains("*/")
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || punct.as_bytes().contains(&b))
}

/// A MathML length attribute value as CSS text, with whether it is (or contains) a
/// percentage. Only a validated, harmless subset of CSS is emitted into the shared hint string.
fn math_attr_lp(value: &str) -> Option<(String, bool)> {
    let v = value.trim();
    if !safe_css_text(v, ".%+-*/(), \t") {
        return None;
    }
    let toks: Vec<crate::tokenizer::Token> = crate::tokenizer::tokenize(v)
        .into_iter()
        .filter(|t| !matches!(t, crate::tokenizer::Token::Whitespace))
        .collect();
    let lp = crate::values::parse_lp(&toks, true)?;
    let pct = toks
        .iter()
        .any(|t| matches!(t, crate::tokenizer::Token::Percentage(_)))
        || matches!(lp, crate::values::Lp::Percent(_));
    Some((v.to_owned(), pct))
}

/// A validated single-token CSS value (colour or length) safe to embed in a declaration string.
fn safe_attr_value(value: &str, property: &str) -> Option<String> {
    let v = value.trim();
    if !safe_css_text(v, "#.%+-*/(), \t") {
        return None;
    }
    let css = format!("{property}:{v};");
    (!presentational_hints(&css).is_empty()).then(|| v.to_owned())
}

/// The requested line-ascent of an `mspace` element from its `height` attribute (MathML Core
/// §3.2.5): px, 0 when absent, invalid or a percentage.
fn math_space_ascent(data: &lode_dom::ElementData, ctx: &Ctx) -> f32 {
    let Some((raw, pct)) = data.attr("height").and_then(math_attr_lp) else {
        return 0.0;
    };
    if pct {
        return 0.0;
    }
    let toks: Vec<crate::tokenizer::Token> = crate::tokenizer::tokenize(&raw)
        .into_iter()
        .filter(|t| !matches!(t, crate::tokenizer::Token::Whitespace))
        .collect();
    let Some(lp) = crate::values::parse_lp(&toks, true) else {
        return 0.0;
    };
    match resolve_lp(&lp, ctx) {
        LengthPercentage::Px(p) if p.is_finite() => p.max(0.0),
        _ => 0.0,
    }
}

fn presentational_hint_css(
    doc: &lode_dom::Document,
    el: lode_dom::NodeId,
    data: &lode_dom::ElementData,
    smil: &std::cell::OnceCell<crate::SmilHrefIndex>,
) -> String {
    let mut css = String::new();
    if data.namespace == lode_dom::Namespace::MathMl {
        // Presentation hints are below author rules. Emit only parsed values,
        // never the attribute text, into the shared declarations cache.
        if let Some(level) = data.attr("scriptlevel").map(str::trim)
            && let Ok(n) = level.parse::<i32>()
        {
            if level.starts_with(['+', '-']) {
                css.push_str(&format!("math-depth:add({n});"));
            } else {
                css.push_str(&format!("math-depth:{n};"));
            }
        }
        match data.attr("displaystyle") {
            Some("true") => css.push_str("math-style:normal;"),
            Some("false") => css.push_str("math-style:compact;"),
            _ => {}
        }
        match data.attr("dir").map(str::trim) {
            Some(d) if d.eq_ignore_ascii_case("ltr") => css.push_str("direction:ltr;"),
            Some(d) if d.eq_ignore_ascii_case("rtl") => css.push_str("direction:rtl;"),
            _ => {}
        }
        for (attr, property) in [
            ("mathcolor", "color"),
            ("mathbackground", "background-color"),
        ] {
            if let Some(v) = data.attr(attr).and_then(|v| safe_attr_value(v, property)) {
                css.push_str(&format!("{property}:{v};"));
            }
        }
        if let Some(v) = data
            .attr("mathsize")
            .and_then(|v| safe_attr_value(v, "font-size"))
        {
            css.push_str(&format!("font-size:{v};"));
        }
        if data.name == "mspace" {
            // The requested line-ascent comes from the height attribute alone; a comment (which
            // parses to no declaration) keeps two mspaces whose CSS hints coincide but whose
            // height attributes differ (height vs depth) from sharing one computed style.
            if let Some(h) = data.attr("height") {
                css.push_str("/*mh=");
                for b in h.as_bytes().iter().take(256) {
                    css.push_str(&format!("{b:02x}"));
                }
                css.push_str("*/");
            }
            // MathML Core §3.2.5: width and height/depth attributes are presentational hints
            // for the width and height properties when they are lengths, not percentages.
            if let Some((v, pct)) = data.attr("width").and_then(math_attr_lp)
                && !pct
            {
                css.push_str(&format!("width:{v};"));
            }
            let height = data.attr("height").and_then(math_attr_lp);
            let depth = data.attr("depth").and_then(math_attr_lp);
            let is_len = |v: &Option<(String, bool)>| v.as_ref().is_some_and(|(_, p)| !*p);
            match (data.attr("height"), data.attr("depth")) {
                (Some(_), Some(_)) if is_len(&height) && is_len(&depth) => {
                    if let (Some((h, _)), Some((d, _))) = (height, depth) {
                        css.push_str(&format!("height:calc({h} + {d});"));
                    }
                }
                (Some(_), None) if is_len(&height) => {
                    if let Some((h, _)) = height {
                        css.push_str(&format!("height:{h};"));
                    }
                }
                (None, Some(_)) if is_len(&depth) => {
                    if let Some((d, _)) = depth {
                        css.push_str(&format!("height:{d};"));
                    }
                }
                _ => {}
            }
        }
        return css;
    }
    let html = data.namespace == lode_dom::Namespace::Html;
    // SMIL animations give SVG attributes other values at the document's clock time.
    let animated = if data.namespace == lode_dom::Namespace::Svg {
        if doc.may_have_smil_animations() {
            // One document scan for the whole pass, not one per element.
            crate::animated_attributes_in(
                doc,
                el,
                smil.get_or_init(|| crate::SmilHrefIndex::new(doc)),
            )
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let svg_attr = |name: &str| {
        animated
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .or_else(|| data.attr(name))
    };
    match data.name.as_str() {
        "svg" if data.namespace == lode_dom::Namespace::Svg => {
            for name in ["width", "height"] {
                if let Some(v) = svg_attr(name).and_then(svg_dimension) {
                    css.push_str(&format!("{name}:{v};"));
                }
            }
        }
        "img" | "iframe" | "canvas" => {
            for name in ["width", "height"] {
                if let Some(v) = data.attr(name).and_then(html_dimension) {
                    css.push_str(&format!("{name}:{v};"));
                }
            }
            if html && data.name != "iframe" {
                css.push_str(&ratio_hint(data));
            }
        }
        "video" if html => {
            for name in ["width", "height"] {
                if let Some(v) = data.attr(name).and_then(html_dimension) {
                    css.push_str(&format!("{name}:{v};"));
                }
            }
            css.push_str(&ratio_hint(data));
        }
        "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if html => {
            // HTML rendering hints have lower priority than author declarations.
            // Only emit fixed CSS strings, never the attribute itself.
            if let Some(align) = data.attr("align") {
                if align.eq_ignore_ascii_case("center") || align.eq_ignore_ascii_case("middle") {
                    css.push_str("text-align:center;");
                } else if align.eq_ignore_ascii_case("left") {
                    css.push_str("text-align:left;");
                } else if align.eq_ignore_ascii_case("right") {
                    css.push_str("text-align:right;");
                } else if align.eq_ignore_ascii_case("justify") {
                    css.push_str("text-align:justify;");
                }
            }
        }
        "table" | "tr" | "td" | "th" | "col" | "colgroup" if html => {
            let name = data.name.as_str();
            let dims: &[&str] = match name {
                "col" | "colgroup" => &["width"],
                "tr" => &["height"],
                _ => &["width", "height"],
            };
            for dim in dims {
                if let Some(v) = data.attr(dim).and_then(html_dimension) {
                    css.push_str(&format!("{dim}:{v};"));
                }
            }
            if name == "table" {
                if let Some(n) = data.attr("cellspacing").and_then(table_length) {
                    css.push_str(&format!("border-spacing:{n}px;"));
                }
            } else if matches!(name, "td" | "th")
                && let Some(n) = cell_padding(doc, el)
            {
                css.push_str(&format!("padding:{n}px;"));
            }
        }
        "input" if html && lode_dom::forms::is_image(data) => {
            for name in ["width", "height"] {
                if let Some(v) = data.attr(name).and_then(html_dimension) {
                    css.push_str(&format!("{name}:{v};"));
                }
            }
            css.push_str(&ratio_hint(data));
        }
        "input" if html => {
            if lode_dom::forms::input_type(data).is_some_and(|t| t.is_text_field()) {
                let n = control_count(data.attr("size"), 20, MAX_CONTROL_COLS);
                css.push_str(&format!("contain-intrinsic-width:{n}px;"));
            }
        }
        "textarea" if html => {
            let cols = control_count(data.attr("cols"), 20, MAX_CONTROL_COLS);
            let rows = control_count(data.attr("rows"), 2, MAX_CONTROL_ROWS);
            css.push_str(&format!(
                "contain-intrinsic-width:{cols}px;contain-intrinsic-height:{rows}px;"
            ));
        }
        "select" if html && lode_dom::forms::select_is_list_box(data) => {
            let rows = lode_dom::forms::select_display_size(data);
            css.push_str(&format!(
                "overflow:hidden;line-height:calc(1.2em + 1px);\
                 height:calc({rows} * (1.2em + 1px) + 2px);\
                 padding:0 2px;vertical-align:text-bottom;\
                 border-radius:2px;background-color:light-dark(#fff, #3b3b3b);"
            ));
        }
        "option" | "optgroup" if html => {
            // The UA sheet hides them; inside a list box an `option` shows as a row, and an
            // author `display` (e.g. `display: none`) wins over this hint (author origin,
            // specificity 0, lowest).
            let in_list_box = lode_dom::forms::select_of(doc, el)
                .and_then(|s| doc.element(s))
                .is_some_and(lode_dom::forms::select_is_list_box);
            if in_list_box {
                css.push_str("display:block;");
            }
        }
        _ => {}
    }
    if html {
        crate::legacy_html::hints(doc, el, data, &mut css);
    } else if data.namespace == lode_dom::Namespace::Svg {
        let inner = data.name != "svg"
            || (doc.node(el).parent())
                .and_then(|p| doc.element(p))
                .is_some_and(|p| p.namespace == lode_dom::Namespace::Svg);
        crate::svg::hints(data, inner, &animated, &mut css);
    }
    css
}

/// The declarations of [`presentational_hint_css`].
fn presentational_hints(css: &str) -> Vec<Declaration> {
    if css.is_empty() {
        return Vec::new();
    }
    crate::svg::parsing_attributes(|| parse_declarations(&tokenize(css), &mut Vec::new()))
}

/// The largest `cellspacing` / `cellpadding` (px) that is used (larger ones are clamped).
pub const MAX_TABLE_ATTR: u32 = 10_000;

/// A `cellspacing` / `cellpadding` value: leading ASCII digits (a non-negative integer), clamped
/// to [`MAX_TABLE_ATTR`]; `None` when it does not start with a digit.
pub(crate) fn table_length(v: &str) -> Option<u32> {
    let digits: String = v
        .trim_matches(|c: char| c.is_ascii_whitespace())
        .chars()
        .take_while(char::is_ascii_digit)
        .take(9)
        .collect();
    digits.parse::<u32>().ok().map(|n| n.min(MAX_TABLE_ATTR))
}

/// The `cellpadding` of the table of the cell `el`, if it has a valid one.
fn cell_padding(doc: &lode_dom::Document, el: lode_dom::NodeId) -> Option<u32> {
    let table = crate::legacy_html::table_of(doc, el)?;
    table.attr("cellpadding").and_then(table_length)
}

/// The largest `size` / `cols` of a form control that is used (larger ones are clamped).
pub const MAX_CONTROL_COLS: u32 = 1000;
/// The largest `rows` of a `textarea` that is used.
pub const MAX_CONTROL_ROWS: u32 = 1000;

/// A `size` / `cols` / `rows` value: leading digits, positive; `default` when missing, zero or
/// not a number; clamped to `max`.
fn control_count(v: Option<&str>, default: u32, max: u32) -> u32 {
    let digits: String = v
        .map(|v| v.trim_matches(|c: char| c.is_ascii_whitespace()))
        .unwrap_or("")
        .chars()
        .take_while(char::is_ascii_digit)
        .take(9)
        .collect();
    match digits.parse::<u32>() {
        Ok(0) | Err(_) => default,
        Ok(n) => n.min(max),
    }
}

/// HTML §2.4.4.4 "rules for parsing dimension values", reduced to the common forms: `12`,
/// `12.5`, `12px`-less numbers and `50%`. Returns the CSS length text, `None` when invalid or
/// not positive.
pub(crate) fn html_dimension(value: &str) -> Option<String> {
    let v = value.trim_matches(|c: char| c.is_ascii_whitespace());
    let end = v
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(v.len());
    let (number, rest) = v.split_at(end);
    if number.is_empty() || number.starts_with('.') && number.len() == 1 {
        return None;
    }
    let n: f64 = number.parse().ok()?;
    if !(n.is_finite() && n > 0.0 && n < 1e7) {
        return None;
    }
    // After the number HTML ignores the rest, except that a `%` makes it a percentage.
    Some(if rest.starts_with('%') {
        format!("{n}%")
    } else {
        format!("{n}px")
    })
}

/// The `width` and `height` of an image also give its `aspect-ratio` (HTML §15.4.3), so that it
/// keeps its place while it loads: the ratio of a loaded image is its own.
fn ratio_hint(data: &lode_dom::ElementData) -> String {
    let side = |name| data.attr(name).and_then(html_dimension);
    match (side("width"), side("height")) {
        (Some(w), Some(h)) => match (w.strip_suffix("px"), h.strip_suffix("px")) {
            (Some(w), Some(h)) => format!("aspect-ratio:auto {w}/{h};"),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

/// The `width` or `height` of an `<svg>`. They are presentation attributes, so the value is CSS
/// (`1em`, `50%`, `2rem`), where a bare number is px. Only one plain dimension is taken: it goes
/// into CSS text. `None` when it is something else.
fn svg_dimension(value: &str) -> Option<String> {
    let v = value.trim_matches(|c: char| c.is_ascii_whitespace());
    let end = v
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(v.len());
    let (number, unit) = v.split_at(end);
    let n: f64 = number.parse().ok()?;
    if !(n.is_finite() && (0.0..1e7).contains(&n)) {
        return None;
    }
    match unit {
        "" => Some(format!("{n}px")),
        "%" => Some(format!("{n}%")),
        // An unknown unit makes the declaration invalid, like in a style sheet.
        u if u.len() <= 5 && u.bytes().all(|b| b.is_ascii_alphabetic()) => Some(format!("{n}{u}")),
        _ => None,
    }
}

/// Where a declaration sits for `revert` / `revert-layer`.
#[derive(Copy, Clone)]
struct HistoryPos {
    /// Whether the declaration is in the user agent origin (presentational hints are author).
    ua: bool,
    /// Layer order within the origin, regardless of importance: hints lowest, layers by
    /// creation order, unlayered styles above them and element-attached styles highest.
    layer: i64,
}
/// A longhand's declarations in cascade order, each with the declaration that wins for it at
/// that point (`None`: no value, so the property is unset).
type HistoryEntry<'a> = (HistoryPos, Option<&'a DeclKind>, bool);

/// Most history entries one element's `revert` / `revert-layer` declarations look at together;
/// past it they resolve as `unset`. Bounds the work of hostile sheets.
const MAX_ROLLBACK_STEPS: usize = 1 << 17;

fn has_rollback(kind: &DeclKind) -> bool {
    match kind {
        DeclKind::Longhand(_, v) => matches!(v, DeclValue::Revert | DeclValue::RevertLayer),
        DeclKind::Logical(flows) => flows.iter().any(has_rollback),
        _ => false,
    }
}

/// The first part of a [`CascadeKey`]: the origin and importance, then the tree the declaration
/// comes from. Outer trees (a larger rank) win among normal declarations, inner ones among
/// important ones (CSS Scoping 1 §3.3.1).
fn tree_level(origin: Origin, important: bool, rank: u8) -> u16 {
    let rank = if important { u8::MAX - rank } else { rank };
    u16::from(importance_level(origin, important)) << 8 | u16::from(rank)
}

/// The place of a normal declaration of the tree of `rank` for `revert-layer`: the layers of
/// inner trees are below those of outer ones. The `style` attribute comes after every layer.
fn layer_place(rank: u8, layer: Option<u32>) -> i64 {
    (i64::from(rank) << 33) + layer.map_or(1 << 32, i64::from)
}

fn history_pos(key: &CascadeKey, layer: i64) -> HistoryPos {
    HistoryPos {
        ua: !key.1 && matches!(key.0 >> 8, 0 | 3),
        layer,
    }
}

/// The declaration a `revert` (Cascade 5 §7.3: the user agent's declarations, as there is no
/// user origin) or `revert-layer` (§7.3.2: those of earlier layers of the same origin, and of
/// the user agent) at `pos` rolls back to, whatever their importance: the highest priority
/// one among the declarations before it in `hist` (cascade order). A later layer's important
/// declaration does not count, as the layers from the current one on are ignored.
fn roll_back<'a>(
    hist: &[HistoryEntry<'a>],
    pos: HistoryPos,
    to_origin: bool,
    steps: &mut usize,
) -> Option<(&'a DeclKind, bool)> {
    if pos.ua {
        return None;
    }
    for (p, d, hint) in hist.iter().rev() {
        if *steps == 0 {
            return None;
        }
        *steps -= 1;
        if p.ua || (!to_origin && p.layer < pos.layer) {
            return d.map(|d| (d, *hint));
        }
    }
    None
}

#[derive(Default)]
struct Priority {
    props: Vec<Prop>,
    // Preserve the underlying values for implicit keyframe endpoints.
    base: Option<VarMap>,
    /// Whether the user agent's `margin-top` and `margin-bottom` won.
    ua_margins: (bool, bool),
}
/// Sorts the declarations that apply to one element (or generated box) by cascade order and
/// returns the winning value of every longhand plus the computed custom properties.
/// `(hints, attr_decls)` are the presentational hints and the `style` attribute of the element.
/// With `field_sizing` (the element is a form control whose hints include its default
/// `size` / `cols` / `rows` size), a winning `field-sizing: content` drops the hint's
/// `width` / `height` so the control sizes to its content instead (CSS UI 4).
#[allow(clippy::too_many_arguments)]
fn cascade_declarations(
    sheets: &[&Stylesheet],
    matched: &[Hit],
    layer_keys: &LayerKeys,
    (hints, attr_decls): (&[Declaration], &[Declaration]),
    field_sizing: bool,
    env: &VarEnv<'_>,
    hasher: &RandomState,
    var_budget: &mut Budget,
    pool: &mut CascadedPool,
) -> (Cascaded, VarMap, Priority) {
    // (level, specificity, sheet, rule, declaration index) -> declaration
    let count = matched
        .iter()
        .map(|h| sheets[h.0].rules[h.1].declarations.len())
        .sum::<usize>()
        + hints.len()
        + attr_decls.len();
    let mut applicable: Vec<(CascadeKey, &Declaration, i64)> = Vec::with_capacity(count);
    let quirks = env.doc.quirks_mode();
    for &(si, ri, spec, prox, rank) in matched {
        let sheet = sheets[si];
        for (di, d) in sheet.rules[ri].declarations.iter().enumerate() {
            if d.quirk && !quirks {
                continue;
            }
            let level = tree_level(sheet.origin, d.important, rank);
            let key = match sheet.rules[ri].layer {
                Some(l) => layer_keys[si]
                    .get(l)
                    .copied()
                    .flatten()
                    .unwrap_or(UNLAYERED),
                None => UNLAYERED,
            };
            let layer = if d.important { key.1 } else { key.0 };
            applicable.push((
                (level, false, layer, spec, u32::MAX - prox, si, ri, di),
                d,
                layer_place(rank, Some(key.0)),
            ));
        }
    }
    // Presentational hints (HTML §15.3.3 and §15.4.3: `<img width height>`): author level with
    // specificity 0 before every author rule, so they beat the user agent sheet and lose to any
    // author declaration. Level 0 with the inline-style flag sorts after the UA rules and
    // before the author rules.
    for (di, d) in hints.iter().enumerate() {
        applicable.push((
            (
                tree_level(Origin::UserAgent, false, OWN_RANK),
                true,
                0,
                (0, 0, 0),
                u32::MAX,
                usize::MAX,
                usize::MAX,
                di,
            ),
            d,
            -1,
        ));
    }
    for (di, d) in attr_decls.iter().enumerate() {
        if d.quirk && !quirks {
            continue;
        }
        let level = tree_level(Origin::Author, d.important, OWN_RANK);
        let max = (u32::MAX, u32::MAX, u32::MAX);
        applicable.push((
            (level, true, 0, max, u32::MAX, usize::MAX, usize::MAX, di),
            d,
            layer_place(OWN_RANK, None),
        ));
    }
    applicable.sort_by_key(|a| a.0);
    let parent_size = DeclKind::Longhand(Prop::FontSize, DeclValue::Unset);
    let mut winners: [Option<&DeclKind>; PROP_COUNT] = [None; PROP_COUNT];
    let mut custom: Vec<(&Arc<str>, &CustomValue)> = Vec::new();
    // When logical properties occur, resolve their axes before mapping any
    // competing physical declarations. The properties needed to compute
    // registered variables and the axes are themselves never logical.
    let logical = applicable
        .iter()
        .any(|(_, d, _)| matches!(d.kind, DeclKind::Logical(_)));
    // `revert` / `revert-layer` need the declarations that lost, so a per-longhand history is
    // kept (in cascade order) only when some declaration uses them.
    let any_revert = applicable.iter().any(|(_, d, _)| has_rollback(&d.kind));
    let mut history: Vec<Vec<HistoryEntry<'_>>> = if any_revert {
        vec![Vec::new(); PROP_COUNT]
    } else {
        Vec::new()
    };
    let mut steps = MAX_ROLLBACK_STEPS;
    // Presentational hints are the inline-flagged declarations with specificity 0.
    let is_hint = |key: &CascadeKey| key.1 && key.3 == (0, 0, 0);
    let mut important = Priority::default();
    let mut protected = std::collections::HashSet::new();
    let mut hint_winners = [false; PROP_COUNT];
    // The longhands some declaration set: a few of the many.
    let mut set = [0u64; PROP_COUNT.div_ceil(64)];
    for (_, d, _) in &applicable {
        if let DeclKind::Custom(name, v) = &d.kind {
            if d.important && env.samples.is_some() {
                protected.insert(name.as_ref());
            }
            custom.push((name, v));
        }
    }
    let mut choose = |flow: Option<usize>, winners: &mut [Option<_>], important: &mut Priority| {
        for (key, d, lo) in &applicable {
            let kind = match &d.kind {
                DeclKind::Logical(flows) => match flow {
                    Some(i) => &flows[i],
                    None => continue,
                },
                k => k,
            };
            match kind {
                DeclKind::Longhand(p, _) | DeclKind::Pending(p, _) => {
                    let early = matches!(
                        p,
                        Prop::Direction | Prop::WritingMode | Prop::MathDepth | Prop::FontSize
                    );
                    if logical && early != flow.is_none() {
                        continue;
                    }
                    let mut won = Some(kind);
                    let mut from_hint = is_hint(key);
                    if any_revert {
                        let pos = history_pos(key, *lo);
                        let hist = &mut history[*p as usize];
                        if let DeclKind::Longhand(
                            _,
                            v @ (DeclValue::Revert | DeclValue::RevertLayer),
                        ) = kind
                        {
                            match roll_back(hist, pos, matches!(v, DeclValue::Revert), &mut steps) {
                                Some((w, h)) => {
                                    won = Some(w);
                                    from_hint = h;
                                }
                                None => {
                                    won = None;
                                    from_hint = false;
                                }
                            }
                        }
                        hist.push((pos, won, from_hint));
                    }
                    if d.important && !important.props.contains(p) {
                        important.props.push(*p);
                    }
                    winners[*p as usize] = won;
                    set[*p as usize / 64] |= 1 << (*p as usize % 64);
                    hint_winners[*p as usize] = from_hint;
                    if quirks {
                        let ua = matches!(key.0 >> 8, 0 | 3) && !key.1;
                        match p {
                            Prop::MarginTop => important.ua_margins.0 = ua,
                            Prop::MarginBottom => important.ua_margins.1 = ua,
                            _ => {}
                        }
                    }
                }
                DeclKind::Custom(..) | DeclKind::Logical(_) => {}
            }
        }
    };
    choose(None, &mut winners, &mut important);
    // Registered properties (`@property`): non-inheriting ones start from their initial value,
    // and declared values are computed against the element's own font size.
    let parent_vars = env.vars;
    let mut rc = RegCtx {
        reg: env.reg,
        ctx: None,
        env: env.env,
        attrs: Some((env.doc, env.el)),
        siblings: Some(env.sibling_index),
        vp: env.vp,
    };
    let base = if env.reg.non_inheriting().is_empty() {
        parent_vars.clone()
    } else {
        var_budget.start_element();
        reset_non_inherited(parent_vars, &rc, hasher, var_budget)
    };
    let vars = if custom.is_empty() && env.samples.is_none() {
        base
    } else {
        if !env.reg.is_empty() {
            let p = env.parent;
            let parent_ctx =
                Ctx::with_ratios(p.font_size, env.rem, env.vp, unit_ratios(env.fonts, p))
                    .with_cq(env.cq)
                    .with_lh(line_height_px(env.fonts, p))
                    .with_rlh(env.rlh);
            // A `math-depth` set with `var()` is not known yet: `font-size: math` uses the
            // parent's depth.
            let depth = match winners[Prop::MathDepth as usize] {
                Some(DeclKind::Longhand(_, DeclValue::Specified(Value::MathDepth(d)))) => {
                    math_depth_value(d, p.math_depth, p.math_style)
                }
                Some(DeclKind::Longhand(_, DeclValue::Initial)) => 0,
                _ => p.math_depth,
            };
            let size = |v: &DeclValue| match v {
                DeclValue::Specified(Value::FontSize(v)) => {
                    clamp_font_size(font_size_value(v, p, &parent_ctx, env.fonts, depth))
                }
                DeclValue::Initial => MEDIUM_FONT_SIZE,
                _ => p.font_size,
            };
            let lengths = |fs: f32| {
                Some(
                    Ctx::with_ratios(fs, env.rem, env.vp, unit_ratios(env.fonts, p))
                        .with_cq(env.cq)
                        .with_lh(line_height_px(env.fonts, p))
                        .with_rlh(env.rlh),
                )
            };
            match winners[Prop::FontSize as usize] {
                Some(DeclKind::Longhand(_, v)) => rc.ctx = lengths(size(v)),
                // A font size set with `var()` is only known with the custom properties: they are
                // computed for the parent's size, and again below for the one that gives.
                Some(DeclKind::Pending(prop, pending))
                    if custom.iter().any(|(name, _)| env.reg.get(name).is_some()) =>
                {
                    let mut size_for = |fs: f32| {
                        rc.ctx = lengths(fs);
                        let vars = compute_element_vars(
                            parent_vars,
                            &base,
                            &custom,
                            &rc,
                            hasher,
                            var_budget,
                        );
                        let mut cache = Vec::new();
                        size(&resolve_pending(
                            *prop, pending, &vars, &rc, hasher, var_budget, &mut cache,
                        ))
                    };
                    let fs = size_for(p.font_size);
                    // Another size with its own `em`: the two depend on each other, and a font
                    // size in a cycle is invalid at computed-value time.
                    if fs != p.font_size && size_for(fs) != fs {
                        rc.ctx = lengths(p.font_size);
                        winners[Prop::FontSize as usize] = Some(&parent_size);
                    }
                }
                _ => rc.ctx = lengths(p.font_size),
            }
        }
        if let Some((samples, transitions)) = env.samples {
            important.base = Some(if custom.is_empty() {
                base.clone()
            } else {
                compute_element_vars(parent_vars, &base, &custom, &rc, hasher, var_budget)
            });
            custom.extend(
                samples
                    .iter()
                    .filter(|(k, _)| !protected.contains(k.as_ref()))
                    .chain(transitions)
                    .map(|(k, v)| (k, v)),
            );
        }
        compute_element_vars(parent_vars, &base, &custom, &rc, hasher, var_budget)
    };
    let mut cascaded = pool.take();
    let mut pending_cache: PendingCache = Vec::new();
    let mut budget_started = !custom.is_empty();
    if logical {
        // Share the substitution cache with the final pass: a pending
        // direction/writing-mode must not spend its substitution budget twice.
        let mut axis = |prop: Prop| match winners[prop as usize] {
            Some(DeclKind::Longhand(_, v)) => v.clone(),
            Some(DeclKind::Pending(_, pending)) => {
                if !budget_started {
                    var_budget.start_element();
                    budget_started = true;
                }
                resolve_pending(
                    prop,
                    pending,
                    &vars,
                    &rc,
                    hasher,
                    var_budget,
                    &mut pending_cache,
                )
            }
            _ => DeclValue::Inherit,
        };
        let direction = match axis(Prop::Direction) {
            DeclValue::Specified(Value::Direction(d)) => d,
            DeclValue::Initial => Direction::Ltr,
            _ => env.parent.direction,
        };
        let mode = match axis(Prop::WritingMode) {
            DeclValue::Specified(Value::WritingMode(m)) => m,
            DeclValue::Initial => WritingMode::HorizontalTb,
            _ => env.parent.writing_mode,
        };
        choose(
            Some(crate::logical::flow_index(mode, direction)),
            &mut winners,
            &mut important,
        );
    }
    // The rounded corners in the user agent sheet are part of the native look of a control. A
    // background or border of the page takes that away (CSS UI 4 §7.2, HTML §15.5.1).
    const CORNERS: [Prop; 4] = [
        Prop::BorderTopLeftRadius,
        Prop::BorderTopRightRadius,
        Prop::BorderBottomRightRadius,
        Prop::BorderBottomLeftRadius,
    ];
    if winners[CORNERS[0] as usize].is_some() {
        let of_page = |key: &CascadeKey| key.0 >> 8 != 0 || key.1;
        let sets = |on: &dyn Fn(Prop) -> bool| {
            applicable.iter().any(|(key, d, _)| {
                of_page(key)
                    && match &d.kind {
                        DeclKind::Longhand(p, _) | DeclKind::Pending(p, _) => on(*p),
                        DeclKind::Logical(flows) => flows.iter().any(|k| {
                            matches!(k, DeclKind::Longhand(p, _) | DeclKind::Pending(p, _) if on(*p))
                        }),
                        DeclKind::Custom(..) => false,
                    }
            })
        };
        let look = |p: Prop| {
            matches!(p, Prop::BackgroundColor | Prop::BackgroundImage)
                || SIDES.iter().any(|&s| {
                    [
                        Prop::border_width(s),
                        Prop::border_style(s),
                        Prop::border_color(s),
                    ]
                    .contains(&p)
                })
        };
        let none = Value::Appearance(crate::Appearance::None);
        let bare = match winners[Prop::Appearance as usize] {
            Some(DeclKind::Longhand(_, DeclValue::Specified(v))) => *v == none,
            Some(DeclKind::Longhand(_, DeclValue::Initial | DeclValue::Unset)) => true,
            _ => false,
        };
        if !sets(&|p| CORNERS.contains(&p)) && (bare || sets(&look)) {
            for p in CORNERS {
                winners[p as usize] = None;
            }
        }
    }
    // Only slots with a winning declaration are written (most elements set few), in the order of
    // the properties.
    let set_slots = set.iter().enumerate().flat_map(|(word, &bits)| {
        std::iter::successors(Some(bits), |b| Some(b & b.wrapping_sub(1)))
            .take_while(|&b| b != 0)
            .map(move |b| word * 64 + b.trailing_zeros() as usize)
    });
    for i in set_slots {
        let Some(winner) = winners[i] else { continue };
        cascaded[i] = match winner {
            DeclKind::Custom(..) | DeclKind::Logical(_) => continue,
            DeclKind::Longhand(_, v) => Some(v.clone()),
            DeclKind::Pending(p, pending) => {
                if !budget_started {
                    var_budget.start_element();
                    budget_started = true;
                }
                Some(resolve_pending(
                    *p,
                    pending,
                    &vars,
                    &rc,
                    hasher,
                    var_budget,
                    &mut pending_cache,
                ))
            }
        };
    }
    // `field-sizing: content` on a form control replaces its default `size` / `cols` /
    // `rows` size, so the control sizes to its value (or placeholder) (CSS UI 4).
    if field_sizing {
        let content = match &cascaded[Prop::FieldSizing as usize] {
            Some(DeclValue::Specified(Value::FieldSizing(FieldSizing::Content))) => true,
            Some(DeclValue::Inherit) => env.parent.field_sizing == FieldSizing::Content,
            _ => false,
        };
        if content {
            for p in [
                Prop::Width,
                Prop::Height,
                Prop::ContainIntrinsicWidth,
                Prop::ContainIntrinsicHeight,
            ] {
                if hint_winners[p as usize] {
                    cascaded[p as usize] = None;
                }
            }
        }
    }
    (cascaded, vars, important)
}

pub(crate) fn run(
    doc: &Document,
    sheets: &[&Stylesheet],
    vp: Viewport,
    containers: &crate::ContainerSizes,
    fonts: &dyn crate::FontMetricsSource,
    env: Environment,
) -> StyledDocument {
    run_with_budget(doc, sheets, vp, containers, fonts, true, None, env, None).0
}

/// [`run`] with the animated values of running transitions applied. `before` are styles of the
/// document from before, whose indexes serve again when the sheets are the same.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_animated(
    doc: &Document,
    sheets: &[&Stylesheet],
    vp: Viewport,
    containers: &crate::ContainerSizes,
    fonts: &dyn crate::FontMetricsSource,
    anim: &crate::Overrides,
    env: Environment,
    before: Option<&StyledDocument>,
) -> StyledDocument {
    let anim = Some(anim);
    run_with_budget(doc, sheets, vp, containers, fonts, true, anim, env, before).0
}

/// Notes the before-change values of the custom properties `style`'s transition snapshot lists,
/// read from `el`'s stored custom property map (the cascade computes `style` before replacing
/// them). A style change that newly declares a custom property transition has no snapshot in its
/// before-change style.
fn capture_before_vars(
    out: &mut StyledDocument,
    registry: &Registry,
    hasher: &RandomState,
    el: lode_dom::NodeId,
    style: &ComputedStyle,
) {
    let Some(t) = style.transition.as_deref() else {
        return;
    };
    if !t.has_variables() {
        return;
    }
    let Some(old) = out.vars_of(el).cloned() else {
        return;
    };
    let values = t.before_values(&old, registry, hasher);
    out.set_before_vars(el, values);
}

/// The animations origin of a generated box that can transition (`::before`, `::after`,
/// `::marker`; see `transition.rs`), as `Pass::visit` applies it to its element: the animated
/// values of its running transitions replace their properties' values in `ps`, and the
/// after-change values they replace are kept for `Transitions::after_style`, as are those of the
/// properties it inherits from an animated element (its element's after-change values) when it
/// has a transition style. `cascaded` holds its cascaded values, `extra` its element's, `old`
/// its style before. Notes a transition style and its before-change style; returns whether it
/// has a transition style.
fn animate_pseudo(
    out: &mut StyledDocument,
    anim: Option<&crate::Overrides>,
    (el, which): (lode_dom::NodeId, PseudoElement),
    (ps, cascaded, extra): (&mut ComputedStyle, &Cascaded, &Extra),
    old: Option<&crate::SharedStyle>,
) -> bool {
    let has_transition = ps.has_motion();
    if has_transition {
        out.note_transitions();
        if let Some(prev) = old {
            out.set_pseudo_before_change(el, which, prev.clone());
        }
    }
    let animated = anim.and_then(|a| a.get_pseudo(el, which));
    let inherited = extra
        .anim_inherit
        .as_deref()
        .filter(|_| has_transition || animated.is_some());
    if animated.is_none() && inherited.is_none() {
        return has_transition;
    }
    let mut base: Vec<(Prop, crate::AnimValue)> = inherited
        .into_iter()
        .flatten()
        .filter(|(p, _)| matches!(act(cascaded, *p), Act::Inherit))
        .cloned()
        .collect();
    for (p, v) in animated.into_iter().flatten() {
        if !base.iter().any(|(q, _)| q == p)
            && let Some(b) = crate::transition::read(ps, *p)
        {
            base.push((*p, b));
        }
        crate::transition::write(ps, *p, v);
    }
    if !base.is_empty() {
        out.set_pseudo_anim_base(el, which, base);
    }
    has_transition
}

/// Whether `el` generates a replaced box (HTML `img`, form controls, `canvas`, `video` or
/// `iframe`, or an outermost SVG `svg`). These are atomic inline-level boxes when `display` is
/// `inline`, not non-atomic inlines (CSS Display 3 §2.2), so containment applies to them.
/// A `<canvas>` keeps this flag also while scripting is disabled (its layout then lays out the
/// fallback children; containment follows this flag, as before fallback support).
fn is_replaced_element(doc: &Document, el: lode_dom::NodeId, inside_svg: bool) -> bool {
    let Some(e) = doc.element(el) else {
        return false;
    };
    match e.namespace {
        lode_dom::Namespace::Html => matches!(
            e.name.as_str(),
            "img"
                | "canvas"
                | "video"
                | "iframe"
                | "input"
                | "textarea"
                | "select"
                | "button"
                | "meter"
                | "progress"
        ),
        lode_dom::Namespace::Svg => !inside_svg && e.name == "svg",
        _ => false,
    }
}

/// `d` as it is computed for elements that have no choice of an inner display type. A form control
/// is a block or an atomic inline whatever table part or list item its style makes it, as in
/// browsers, and what has no contents to show has no box with `contents` (CSS Display 3 §2.5.1).
/// A `<canvas>` is replaced only while scripting is enabled (HTML §4.12.5).
fn own_display(doc: &Document, el: lode_dom::NodeId, d: Display, scripting: bool) -> Display {
    // MathML Core §4.1: for elements that are not MathML elements `block math` / `inline math`
    // computes as `block flow` / `inline flow`.
    if d.is_math()
        && !doc
            .element(el)
            .is_some_and(|e| e.namespace == lode_dom::Namespace::MathMl)
    {
        return match d {
            Display::BlockMath => Display::Block,
            Display::InlineMath => Display::Inline,
            d => d,
        };
    }
    let part = d.is_table_internal();
    if !part
        && !matches!(
            d,
            Display::Inline
                | Display::Table
                | Display::InlineTable
                | Display::ListItem
                | Display::Contents
        )
    {
        return d;
    }
    let name = if doc.is_html_element(el) {
        doc.element(el).map_or("", |e| e.name.as_str())
    } else {
        ""
    };
    let button = name == "button";
    let control = matches!(name, "input" | "textarea" | "select" | "meter" | "progress") || button;
    match d {
        Display::Contents
            if control && !button
                || matches!(name, "img" | "br" | "video" | "iframe" | "object")
                || (name == "canvas" && scripting) =>
        {
            Display::None
        }
        Display::Table | Display::ListItem if control => Display::Block,
        Display::Inline | Display::InlineTable if control => Display::InlineBlock,
        _ if control && part => Display::InlineBlock,
        _ => d,
    }
}

/// `d` blockified (CSS Display 3 §2.7): the computed `display` of a flex or grid item.
/// `contents` and `none` have no box to change.
pub fn blockified(d: Display) -> Display {
    match d {
        Display::Contents => d,
        d => root_display(d),
    }
}

/// The `display` of the root element's box (CSS Display 3 §2.7): the root is blockified.
fn root_display(d: Display) -> Display {
    match d {
        Display::Inline | Display::InlineBlock | Display::Contents => Display::Block,
        Display::InlineMath => Display::BlockMath,
        Display::InlineFlex => Display::Flex,
        Display::InlineGrid => Display::Grid,
        Display::InlineGridLanes => Display::GridLanes,
        Display::InlineTable => Display::Table,
        Display::Ruby => Display::Block,
        d if d.is_table_internal() || d.is_ruby_internal() => Display::Block,
        d => d,
    }
}

/// Of the inherited properties whose after-change values `anim_inherit` holds (an animated
/// ancestor, see [`Extra::anim_inherit`]), writes the after-change value into `style` where
/// `cascaded` inherits it: a starting style inherits from its parent's after-change style
/// (CSS Transitions 2 §3.3).
fn inherit_after_change(
    style: &mut ComputedStyle,
    cascaded: &Cascaded,
    anim_inherit: Option<&[(Prop, crate::AnimValue)]>,
) {
    for (p, v) in anim_inherit.into_iter().flatten() {
        if matches!(act(cascaded, *p), Act::Inherit) {
            crate::transition::write(style, *p, v);
        }
    }
}

/// The starting style (CSS Transitions 2 §3.3) of the generated box `which`, whose
/// style `ps` the cascade of `matched` computed under its element's style `parent` (`extra`):
/// `None` unless the box has a transition style, an `@starting-style` rule for it matches and
/// the pass may compute one more (`left`). `only`: the properties that apply to the box
/// (`::marker`); the others are not cascaded.
#[allow(clippy::type_complexity)]
fn starting_pseudo(
    (views, budget): (&Views<'_, '_>, &mut MatchBudget),
    (which, matched, ps, parent, extra): (
        PseudoElement,
        &[Hit],
        &ComputedStyle,
        &ComputedStyle,
        &Extra,
    ),
    (sheets, font_rules, cq, vp, rem, rlh, fonts, env, doc, el, sibling_index): (
        &[&Stylesheet],
        FontRules<'_>,
        &mut crate::container::CqState<'_>,
        Viewport,
        f32,
        f32,
        &dyn crate::FontMetricsSource,
        Environment,
        &Document,
        lode_dom::NodeId,
        &SiblingIndex,
    ),
    (vars, reg, hasher, var_budget, spare): (
        &VarMap,
        &Registry,
        &RandomState,
        &mut Budget,
        &mut CascadedPool,
    ),
    left: &mut usize,
    only: Option<&[Prop]>,
) -> Option<crate::SharedStyle> {
    if !views.sets.has_starting || ps.transition.is_none() || *left == 0 {
        return None;
    }
    let mut hits = views.matching_starting(budget, Some(which));
    cq.filter(sheets, &mut hits, vp, rem, reg, hasher);
    if hits.is_empty() {
        return None;
    }
    *left -= 1;
    hits.extend_from_slice(matched);
    hits.sort_unstable();
    let (mut sc, _, _) = cascade_declarations(
        sheets,
        &hits,
        &views.sets.layer_keys,
        (&[], &[]),
        false,
        &VarEnv {
            samples: None,
            vars,
            reg,
            parent,
            rem,
            rlh,
            root: false,
            vp,
            cq: cq.units(vp),
            fonts,
            env,
            doc,
            el,
            sibling_index,
        },
        hasher,
        var_budget,
        spare,
    );
    if let Some(only) = only {
        if which == PseudoElement::Marker {
            restrict_marker_display(&mut sc);
        }
        let mut allowed = spare.take();
        for &p in only {
            allowed[p as usize] = sc[p as usize].take();
        }
        spare.give(std::mem::replace(&mut sc, allowed));
    }
    let (mut style, _) = compute_element(
        &sc,
        parent,
        extra,
        rem,
        rlh,
        false,
        vp,
        cq.units(vp),
        fonts,
        font_rules,
    );
    inherit_after_change(
        &mut style,
        &sc,
        extra.anim_inherit.as_deref().map(Vec::as_slice),
    );
    spare.give(sc);
    Some(crate::SharedStyle::new(style))
}

/// [`run`] without style sharing (see [`ShareEntry`]), for the tests that compare the two.
pub(crate) fn run_unshared(
    doc: &Document,
    sheets: &[&Stylesheet],
    vp: Viewport,
    containers: &crate::ContainerSizes,
    fonts: &dyn crate::FontMetricsSource,
    env: Environment,
) -> StyledDocument {
    run_with_budget(doc, sheets, vp, containers, fonts, false, None, env, None).0
}

/// [`run`] with sharing on or off, also returning how many elements could share a result and
/// how many did.
#[cfg(test)]
pub(crate) fn run_share_counts(
    doc: &Document,
    sheets: &[&Stylesheet],
    vp: Viewport,
    share: bool,
) -> (StyledDocument, u64, u64) {
    let (out, _, tried, hits) = run_with_budget(
        doc,
        sheets,
        vp,
        &crate::ContainerSizes::default(),
        &crate::NoFontMetrics,
        share,
        None,
        Environment::default(),
        None,
    );
    (out, tried, hits)
}

/// [`run`], also returning the custom property substitution counters (time and memory
/// proxies for tests).
#[cfg(test)]
pub(crate) fn run_with_stats(
    doc: &Document,
    sheets: &[&Stylesheet],
    vp: Viewport,
) -> (StyledDocument, Budget) {
    let (out, budget, _, _) = run_with_budget(
        doc,
        sheets,
        vp,
        &crate::ContainerSizes::default(),
        &crate::NoFontMetrics,
        true,
        None,
        Environment::default(),
        None,
    );
    (out, budget)
}

/// The result of visiting one element (see [`Pass::visit`]).
pub(crate) struct Visit {
    /// The style the element had before, `None` if it had none.
    pub old: Option<crate::SharedStyle>,
    /// Its pseudo-element styles before.
    pub old_pseudos: crate::PseudoSet,
    /// Whether anything its children inherit or read from it differs from before: its computed
    /// style, the extra inherited data, or its custom properties (without `var_change`).
    pub influence: bool,
    /// What its children inherit differently, when that is only a few custom properties.
    pub var_change: Option<Rc<VarChange>>,
    /// Its style before was `display: none` and its style now is not.
    pub shown: bool,
    /// Its style now is `display: none`.
    pub hidden: bool,
    /// What `@container` conditions and units anywhere below it read from its style changed.
    pub container: bool,
    /// Nothing it is computed from changed: it has the styles it had, and `old` and
    /// `old_pseudos` are left out.
    pub kept: bool,
}

/// What the styles of an element were computed from (see [`StyledDocument::set_inputs`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Inputs {
    /// Stands for what the elements below take from this one: another number when that changed.
    pub result: u64,
    /// Hashes of everything that the element's own style and those of its generated boxes and
    /// parts of the text are a function of. `None` when they are computed from more than that.
    pub keys: Option<Keys>,
}

/// See [`Inputs::keys`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Keys {
    /// What the element's own style is computed from, except for its parent.
    pub own: u64,
    /// The result of its parent.
    pub parent: u64,
    /// The generated boxes and the parts of the text.
    pub parts: u64,
}

/// The two halves of `x * y`, folded.
fn fold(x: u64, y: u64) -> u64 {
    let p = u128::from(x) * u128::from(y);
    (p as u64) ^ ((p >> 64) as u64)
}

/// A hasher for the inputs of an element's style: a few numbers for each rule, for each element
/// of a restyle. With secret keys, so that a page cannot choose rules that are taken for others;
/// and only its own elements would have the wrong style.
#[derive(Clone, Copy)]
struct InputHasher {
    state: u64,
    key: u64,
}

impl InputHasher {
    fn new(random: &RandomState) -> Self {
        InputHasher {
            state: random.hash_one(1u8),
            key: random.hash_one(2u8) | 1,
        }
    }
}

impl Hasher for InputHasher {
    fn finish(&self) -> u64 {
        fold(self.state, self.key.rotate_left(32) | 1)
    }

    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.write_u64(u64::from_le_bytes(*w));
        }
        let mut last = [0; 8];
        last[..rest.len()].copy_from_slice(rest);
        self.write_u64(u64::from_le_bytes(last));
        self.write_u64(bytes.len() as u64);
    }

    fn write_u8(&mut self, w: u8) {
        self.write_u64(u64::from(w));
    }

    fn write_u32(&mut self, w: u32) {
        self.write_u64(u64::from(w));
    }

    fn write_u64(&mut self, w: u64) {
        // The sum keeps a product of zero from losing what came before.
        self.state = fold(self.state ^ w, self.key).wrapping_add(self.state.rotate_left(23));
    }

    fn write_usize(&mut self, w: usize) {
        self.write_u64(w as u64);
    }
}

/// The rules that an element or a part of it matches, as they go into [`Inputs`].
struct HitHasher {
    hasher: InputHasher,
}

impl HitHasher {
    /// `part`: what of the element.
    fn add(&mut self, part: u8, hits: &[Hit], sheet_ids: &[u64]) {
        let h = &mut self.hasher;
        h.write_u8(part);
        h.write_usize(hits.len());
        for &(sheet, rule, (a, b, c), proximity, rank) in hits {
            h.write_u64(sheet_ids[sheet]);
            h.write_u32(rule as u32);
            h.write_u64(u64::from(a) << 32 | u64::from(proximity));
            h.write_u64(u64::from(b) << 32 | u64::from(c));
            h.write_u8(rank);
        }
    }

    /// What container query length units are of.
    fn add_units(&mut self, units: crate::container::CqUnits) {
        for v in [units.w, units.h, units.i, units.b] {
            self.hasher.write_u32(v.to_bits());
        }
    }

    fn finish(&self) -> u64 {
        self.hasher.finish()
    }

    /// The hash of what was added, for an element whose parent has the result `parent`.
    fn below(&self, parent: u64) -> u64 {
        let mut hasher = self.hasher;
        hasher.write_u64(parent);
        hasher.finish()
    }
}

/// Whether `el` is an HTML `<input type=file>`, the only element whose
/// `::file-selector-button` pseudo-element exists (CSS Pseudo-Elements 4 §3.5).
fn is_file_input(doc: &lode_dom::Document, el: lode_dom::NodeId) -> bool {
    doc.element(el)
        .is_some_and(|d| lode_dom::forms::input_type(d) == Some(lode_dom::forms::InputType::File))
}

/// Whether a `::first-letter` applies to a box with this `display` (CSS Pseudo-Elements 4 §2.2).
fn has_first_letter(display: Display) -> bool {
    matches!(
        display,
        Display::Block
            | Display::ListItem
            | Display::FlowRootListItem
            | Display::FlowRoot
            | Display::InlineBlock
            | Display::TableCell
            | Display::TableCaption
    )
}

/// The parts of an element in [`HitHasher::add`].
const PART_SELF: u8 = 0;
const PART_BEFORE: u8 = 1;
const PART_AFTER: u8 = 2;
const PART_MARKER: u8 = 3;
const PART_PLACEHOLDER: u8 = 4;
const PART_FIRST_LETTER: u8 = 5;
const PART_HIGHLIGHT: u8 = 6;
const PART_SELECTION: u8 = 7;
const PART_DETAILS_CONTENT: u8 = 8;
const PART_FILE_SELECTOR_BUTTON: u8 = 9;
const PART_TARGET_TEXT: u8 = 10;

/// What a later incremental restyle needs to know about the walk that built a
/// [`StyledDocument`] (see [`crate::restyle`]).
#[derive(Clone, Debug)]
pub(crate) struct IncState {
    /// Typed initial values for CSSOM when there is no explicit variable slot.
    pub registry: Registry,
    /// The key of the custom property maps stored per element.
    pub hasher: RandomState,
    /// `font-size` of the root element (`rem`).
    pub rem: f32,
    /// Line-height of the root element (`rlh`).
    pub rlh: f32,
    pub vp: Viewport,
    /// The environment variables of `env()` (sanitized).
    pub env: Environment,
    /// Upper bound of the bytes of generated content charged so far.
    pub generated_bytes: usize,
    /// The scope root and limit tests since the last full restyle, with those of it.
    pub scope_tests: u64,
    pub features: std::sync::Arc<crate::selector::Features>,
    /// The sheets the styles were computed with.
    pub sheets: Vec<Stylesheet>,
    /// The rule indexes of the sheets, for the next computation with them.
    pub sets: Arc<crate::trees::KeptSets>,
    /// What is known of the `:has()` anchors.
    pub has: crate::has::Answers,
    /// The states of the form controls, once one may have changed.
    pub forms: Option<crate::restyle::FormStates>,
    /// The container sizes the styles were computed with, when they can depend on them (see
    /// [`crate::needs_container_pass`]).
    pub sizes: Option<std::sync::Arc<crate::ContainerSizes>>,
    /// An incremental restyle is possible: no budget or cap was hit, no element has a
    /// `::first-line`, and the elements themselves tell all scope boundaries.
    pub ok: bool,
}

/// Most entries of a [`Pass`]'s style sharing cache. A constant: page content cannot grow it.
/// Lists repeat with a period, `:nth-child(5n)` or a class in turn, and an item has several
/// elements: what repeats must still be there when its turn comes again.
pub(crate) const SHARE_CACHE_SIZE: usize = 256;

/// Style sharing. The cascade of an element (`cascade_declarations`, then
/// `compute_element_into`) is a pure function of the rules it matched (after `@container`
/// filtering), its presentational hints, its `style` attribute, its parent's computed style,
/// extra inherited data and custom properties, the root font size and the container query
/// units; the registrations, viewport, sheets, layer order, fonts and hash key are fixed for a
/// pass. Matching itself always runs, so everything selectors read (classes, attributes, `:hover`,
/// structural pseudo-classes, `:has()`, `:lang()`, `@scope`, ...) is in the matched list. An
/// element whose inputs equal those of an earlier element of the same pass takes a copy of that
/// element's result instead of computing it. Parents are compared by the id of their result
/// (see `Pass::id_path`), so two parents are the same only when one's style, extra data and
/// custom properties are bit-for-bit copies of the other's. Pseudo-elements are still computed
/// per element. Not shared: the root, `dir=auto` / `<bdi>` elements (their direction is set from
/// their text after the cascade), documents with `::first-line` rules (a first-line style
/// reads the element's cascaded values), and results whose custom property substitution
/// had a charge refused, and elements with animated values of running transitions (see
/// `transition.rs`; their children then compare a fresh parent id).
struct ShareEntry {
    /// The result id of the parent.
    parent: u64,
    matched: Vec<Hit>,
    /// [`presentational_hint_css`] of the element.
    hints: String,
    /// The `style` attribute as the cascade used it (`None` when absent or blocked by CSP).
    inline: Option<Box<str>>,
    rem: u32,
    cq: (u32, u32),
    /// Custom property units charged by the computation (all of them succeeded).
    var_used: u64,
    /// The result and its id.
    style: crate::SharedStyle,
    extra: Extra,
    vars: VarMap,
    id: u64,
    /// The computation converted a `ch` or `ex`.
    font_units: bool,
    /// The hash it is found by.
    key: u64,
    /// Another element took its result since the last look for a place.
    used: bool,
}

/// The last results of a pass, by the hash of their inputs.
#[derive(Default)]
struct ShareCache {
    entries: Vec<ShareEntry>,
    index: std::collections::HashMap<u64, usize, lode_dom::NodeHashing>,
    /// Where the search for the next place starts.
    hand: usize,
}

impl ShareCache {
    fn find(&self, key: u64, same: impl FnOnce(&ShareEntry) -> bool) -> Option<usize> {
        let &at = self.index.get(&key)?;
        same(&self.entries[at]).then_some(at)
    }

    /// Adds `entry`, in the place of one that nobody took lately when it is full.
    fn insert(&mut self, entry: ShareEntry) {
        let at = match self.entries.len() < SHARE_CACHE_SIZE {
            true => self.entries.len(),
            false => {
                while std::mem::take(&mut self.entries[self.hand].used) {
                    self.hand = (self.hand + 1) % SHARE_CACHE_SIZE;
                }
                self.hand
            }
        };
        if let Some(old) = self.entries.get(at) {
            if self.index.get(&old.key) == Some(&at) {
                self.index.remove(&old.key);
            }
            self.hand = (at + 1) % SHARE_CACHE_SIZE;
        }
        self.index.insert(entry.key, at);
        match self.entries.get_mut(at) {
            Some(place) => *place = entry,
            None => self.entries.push(entry),
        }
    }
}

/// One walk over (part of) a document's elements: the state of the cascade that is shared by
/// consecutive elements. Elements must be visited in pre-order, each after its parent, but whole
/// subtrees may be skipped (an incremental restyle visits only what changed).
pub(crate) struct Pass<'a, 'o> {
    doc: &'a Document,
    list: &'a SheetList<'a>,
    vp: Viewport,
    /// The environment variables of `env()` (fixed for the pass, like `vp`).
    env: Environment,
    fonts: &'a dyn crate::FontMetricsSource,
    registry: Registry,
    sets: RuleSets<'a>,
    sibling_index: &'a SiblingIndex,
    out: &'o mut StyledDocument,
    rem: f32,
    /// The root element's line-height for `rlh` units.
    rlh: f32,
    cq: crate::container::CqState<'a>,
    pub(crate) budget: MatchBudget,
    hasher: RandomState,
    input_hasher: InputHasher,
    var_budget: Budget,
    /// The flat tree ancestors of the current element (root first), and what its selectors are
    /// matched against. `var_path[i]` and `extra_path[i]` hold the custom properties and extra
    /// data of the ancestor `i`.
    stack: TreeStack<'a>,
    var_path: Vec<VarMap>,
    extra_path: Vec<Extra>,
    generated_bytes: usize,
    auto_dir_budget: usize,
    /// `::first-line` contexts, parallel to `var_path` (see `FirstLineFrame`; boxed, as most
    /// elements have none and a frame holds a style), and the number of first-line styles made
    /// per root and in all.
    fl_frames: Vec<Option<Box<FirstLineFrame>>>,
    /// Whether an element with `::first-line` styles of its own was visited.
    met_first_line: bool,
    fl_used: Vec<usize>,
    fl_total: usize,
    root_el: Option<lode_dom::NodeId>,
    default_style: ComputedStyle,
    default_extra: Extra,
    /// Cascaded-value buffers for reuse.
    spare: CascadedPool,
    /// A cap or budget that changes results was hit.
    capped: bool,
    /// The root element's `font-size` changed (`rem` units everywhere).
    pub(crate) rem_changed: bool,
    /// The root element's line-height changed (`rlh` units everywhere).
    pub(crate) rlh_changed: bool,
    /// Style sharing (see [`ShareEntry`]): whether it is on, the last results (at most
    /// [`SHARE_CACHE_SIZE`]), the result id of each entry of
    /// `var_path`, the next fresh id, and the elements that could share and those that did.
    share: bool,
    share_cache: ShareCache,
    id_path: Vec<u64>,
    next_id: u64,
    /// [`Inputs::result`] of each entry of `var_path`.
    input_path: Vec<u64>,
    pub(crate) share_tried: u64,
    pub(crate) share_hits: u64,
    /// The animated values of running transitions (see `transition.rs`), applied on top of the
    /// computed style of their elements; `None` when there are none.
    anim: Option<&'a crate::Overrides>,
    /// Starting styles this pass may still compute (see [`MAX_STARTING_STYLES_PER_PASS`]).
    starting_left: usize,
    /// Remaining animation effects, offsets and declarations this pass may resolve.
    animation_left: usize,
    /// Position try fallback styles this pass may still compute.
    try_left: usize,
    /// Every element below the next one is visited, whatever it inherits.
    pub(crate) all_below: bool,
    /// The last custom properties that changed, from and to: siblings often have the same.
    last_change: Option<(VarMap, VarMap, Option<Rc<VarChange>>)>,
    /// The `@font-palette-values` rules of `sheets` whose enclosing media conditions match this
    /// pass, in source order.
    palettes: Vec<crate::FontPaletteValues>,
    /// The `@font-feature-values` rules of `sheets` whose enclosing media conditions match this
    /// pass, in source order.
    feature_values: Vec<FontFeatureValues>,
    /// Indices of `feature_values` by lower-cased family name, in source order.
    feature_family_index: HashMap<String, Vec<usize>>,
    /// The SMIL `href` animations of `doc`, scanned once for the pass when an SVG element needs
    /// them (see [`crate::SmilHrefIndex`]).
    smil: std::cell::OnceCell<crate::SmilHrefIndex>,
}

/// Most position try fallback styles one [`Pass`] computes; each is one more style computed from
/// the element's cascaded values with a `@position-try` rule. Past the cap, elements keep no
/// fallback styles (see docs/SECURITY_MODEL.md).
pub(crate) const MAX_POSITION_TRY_STYLES_PER_PASS: usize = 4096;

/// Most starting styles (CSS Transitions 2 §3.3) one [`Pass`] computes, of elements and of
/// generated boxes together. Each is one more cascade of a target the pass computes anyway,
/// and only of one with a transition style that an `@starting-style` rule matches; past the
/// cap, targets get none (they start no transition from one), as no more than
/// [`crate::MAX_RUNNING_PER_DOCUMENT`] transitions can run in a document anyway.
pub(crate) const MAX_STARTING_STYLES_PER_PASS: usize = crate::MAX_RUNNING_PER_DOCUMENT;

impl<'a, 'o> Pass<'a, 'o> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        doc: &'a Document,
        list: &'a SheetList<'a>,
        vp: Viewport,
        fonts: &'a dyn crate::FontMetricsSource,
        containers: &'a crate::ContainerSizes,
        out: &'o mut StyledDocument,
        sibling_index: &'a SiblingIndex,
        (rem, rlh, hasher, generated_bytes): (f32, f32, RandomState, usize),
        sets: RuleSets<'a>,
        env: Environment,
    ) -> Self {
        let sheets = list.document();
        let palettes: Vec<crate::FontPaletteValues> = sheets
            .iter()
            .flat_map(|s| s.font_palette_values_with_environment(vp, &env))
            .cloned()
            .collect();
        // Each feature name resolves independently. A stable sort by normal
        // origin and layer rank preserves source order for ties, including
        // definitions in a layer reopened by a later sheet.
        let mut definitions = Vec::new();
        for (si, s) in sheets.iter().enumerate() {
            for rule in s.font_feature_values_with_environment(vp, &env) {
                let layer = match rule.layer {
                    None => UNLAYERED.0,
                    Some(id) => match sets.layer_keys[si].get(id).copied().flatten() {
                        Some(key) => key.0,
                        None => continue,
                    },
                };
                definitions.push(((importance_level(s.origin, false), layer), rule));
            }
        }
        definitions.sort_by_key(|(key, _)| *key);
        let feature_values: Vec<_> = definitions
            .into_iter()
            .map(|(_, rule)| rule.clone())
            .collect();
        let mut feature_family_index: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, rule) in feature_values.iter().enumerate() {
            for family in &rule.families {
                let list = feature_family_index
                    .entry(family.to_ascii_lowercase())
                    .or_default();
                if list.last() != Some(&i) {
                    list.push(i);
                }
            }
        }
        Pass {
            doc,
            list,
            palettes,
            feature_values,
            feature_family_index,
            smil: std::cell::OnceCell::new(),
            vp,
            env,
            fonts,
            registry: Registry::from_sheets(sheets, vp, &env),
            sets,
            sibling_index,
            out,
            rem,
            rlh,
            cq: crate::container::CqState::new(containers, &list.sheets, doc, env),
            budget: MatchBudget::new(
                MATCH_BUDGET_BASE
                    .saturating_add(MATCH_BUDGET_PER_NODE.saturating_mul(doc.len() as u64)),
            )
            .with_has_budget(
                HAS_BUDGET_BASE
                    .saturating_add(HAS_BUDGET_PER_NODE.saturating_mul(doc.len() as u64)),
            ),
            input_hasher: InputHasher::new(&hasher),
            hasher,
            var_budget: Budget::for_document(doc.len()),
            stack: TreeStack::new(doc, sheets),
            var_path: Vec::new(),
            extra_path: Vec::new(),
            generated_bytes,
            auto_dir_budget: crate::MAX_AUTO_DIR_VISITS,
            fl_frames: Vec::new(),
            met_first_line: false,
            fl_used: Vec::new(),
            fl_total: 0,
            root_el: doc.document_element(),
            default_style: ComputedStyle::default(),
            default_extra: initial_extra(),
            spare: CascadedPool::default(),
            capped: false,
            rem_changed: false,
            rlh_changed: false,
            share: true,
            share_cache: ShareCache::default(),
            id_path: Vec::new(),
            input_path: Vec::new(),
            next_id: 0,
            share_tried: 0,
            share_hits: 0,
            anim: None,
            starting_left: MAX_STARTING_STYLES_PER_PASS,
            animation_left: 65_536,
            try_left: MAX_POSITION_TRY_STYLES_PER_PASS,
            all_below: false,
            last_change: None,
        }
    }

    /// Applies the animated values of `anim` (nothing when it is empty).
    pub(crate) fn with_animations(mut self, anim: &'a crate::Overrides) -> Self {
        self.anim = (!anim.is_empty()).then_some(anim);
        self
    }

    /// Turns style sharing off (the differential tests compare with and without it).
    pub(crate) fn without_sharing(mut self) -> Self {
        self.share = false;
        self
    }

    /// Whether an element with `::first-line` styles of its own was visited.
    pub(crate) fn met_first_line(&self) -> bool {
        self.met_first_line
    }

    /// Whether any `@starting-style` rule applies to this pass.
    pub(crate) fn has_starting(&self) -> bool {
        self.sets.has_starting
    }

    /// Whether a budget or cap that makes results depend on the walk order was hit.
    pub(crate) fn capped(&self) -> bool {
        self.capped
            || self.budget.exhausted()
            || self.var_budget.document_exhausted()
            || self.auto_dir_budget == 0
            || self.cq.exhausted()
            || self.stack.scope_tests().is_none()
    }

    /// The `@scope` tests spent (see [`TreeStack::scope_tests`]).
    pub(crate) fn scope_tests(&self) -> u64 {
        self.stack.scope_tests().unwrap_or(0)
    }

    /// Counts the `@scope` tests of earlier passes as spent in this one.
    pub(crate) fn with_scope_tests(mut self, tests: u64) -> Self {
        self.stack.spend_scope_tests(tests);
        self
    }

    /// Finishes the walk: the data an incremental restyle needs, and the custom property budget.
    pub(crate) fn finish(self) -> (Budget, bool, f32, f32, usize, RandomState) {
        let capped = self.capped();
        (
            self.var_budget,
            capped,
            self.rem,
            self.rlh,
            self.generated_bytes,
            self.hasher,
        )
    }

    /// Drops the styles of the children of `el` (and of everything below them) that are not in
    /// the flat tree: those of a host that no slot takes, or only a slot that is not rendered
    /// itself, and the fallback of a slot in use.
    pub(crate) fn forget_unslotted(&mut self, el: lode_dom::NodeId) {
        let doc = self.doc;
        if doc.shadow_root(el).is_none() && doc.assigned_nodes(el).is_empty() {
            return;
        }
        // Children in a row are mostly in the same slot: it is looked at once.
        let mut last = None;
        for c in doc.children(el) {
            // Below an unstyled one is nothing styled: what was put there is a root of its own.
            if self.out.get(c).is_none() {
                continue;
            }
            let slot = doc.flat_parent(c);
            let rendered = match last {
                Some((of, rendered)) if of == slot => rendered,
                _ => slot.is_some_and(|s| doc.is_flat_inclusive_ancestor(doc.root(), s)),
            };
            last = Some((slot, rendered));
            if !rendered {
                self.out.forget_tree(doc, c);
            }
        }
    }

    /// Walks by `el`, whose style is known not to change, on the way to an element below it.
    /// `false` when it has no style yet.
    pub(crate) fn walk_by(&mut self, el: lode_dom::NodeId) -> bool {
        let doc = self.doc;
        let (Some(data), Some(style), Some(extra), Some(vars)) = (
            doc.element(el),
            self.out.shared(el).cloned(),
            self.out.extra_of(el).cloned(),
            self.out.vars_of(el).cloned(),
        ) else {
            return false;
        };
        self.leave_to(doc.flat_parent(el));
        self.cq.enter(self.stack.depth());
        let index = self.sibling_index;
        let info = |parent_lang| ElementInfo::new(doc, el, data, index, parent_lang);
        self.stack.enter(el, info, self.list, &mut self.budget);
        self.cq.push(self.stack.depth(), el, &style, &vars);
        self.next_id += 1;
        self.id_path.push(self.next_id);
        let input = match self.out.inputs(el) {
            Some(i) => i.result,
            None => self.out.set_inputs(el, None, true),
        };
        self.input_path.push(input);
        self.var_path.push(vars);
        self.extra_path.push(extra);
        self.fl_frames.push(None);
        self.stack.descend();
        true
    }

    /// Gives `el`, whose parent has other custom properties, the ones it inherits, and walks by.
    /// `false` when its style can depend on them: it has to be visited.
    pub(crate) fn carry(&mut self, el: lode_dom::NodeId, change: &VarChange) -> bool {
        let doc = self.doc;
        let (Some(data), Some(vars)) = (doc.element(el), self.out.vars_of(el)) else {
            return false;
        };
        if change.can_reach(doc, el, data)
            || self.out.has_sampled_variables(el)
            || self
                .anim
                .is_some_and(|a| a.has_variables(el) || a.has_pseudos(el))
        {
            return false;
        }
        let vars = change.apply(vars);
        self.leave_to(doc.flat_parent(el));
        let parent = self.input_path.last().copied();
        self.out.set_vars(el, vars, parent);
        self.walk_by(el)
    }

    /// [`Pass::visit`] for an element of which nothing changed but its animated values: they
    /// replace those of the last visit in the style it has, and nothing is matched or cascaded.
    /// `None` when that is not enough and it has to be visited: other properties are animated
    /// than at the last visit, or something besides its style was computed from them.
    pub(crate) fn reanimate(&mut self, el: lode_dom::NodeId) -> Option<Visit> {
        let anim = self.anim?;
        let values = anim.get(el)?;
        let prev = self.out.shared(el)?.clone();
        if self.out.has_sampled_variables(el)
            || anim.has_variables(el)
            || !self.out.animates_only(el, values)
        {
            return None;
        }
        // Whether nothing below it reads what is animated.
        let only_loners = |inherits: u32| values.iter().all(|&(p, _)| loner(p) & !inherits != 0);
        let alone = only_loners(self.out.inherits);
        // The generated boxes are computed with the element: they stay when they are not
        // animated either (one that the element has not got can be: a transition of `display`
        // brings it back) and read nothing of it.
        let pseudos = self.out.pseudos(el);
        if anim.has_pseudos(el)
            || crate::transition::TRANSITION_PSEUDOS
                .into_iter()
                .any(|w| self.out.has_pseudo_anim_base(el, w))
            || !pseudos.is_empty()
                && !(pseudos.only_boxes() && only_loners(self.out.pseudo_inherits))
        {
            return None;
        }
        let mut style = prev.clone();
        for (p, v) in values {
            crate::transition::write(&mut style, *p, v);
        }
        // Which boxes are generated for it, and whether what is below it is shown for the first
        // time, comes from `display`, and `font-size: math` from `math-depth`.
        if style.display != prev.display || style.math_depth != prev.math_depth {
            return None;
        }
        if !self.walk_by(el) {
            return None;
        }
        if style.has_motion() {
            self.out.note_restyled(el);
            self.out.note_transitions();
            self.out.set_before_change(el, prev.clone());
            capture_before_vars(self.out, &self.registry, &self.hasher, el, &style);
        }
        let hidden = style.display == crate::Display::None;
        let same = *prev == *style;
        let influence = !same && !alone && !only_loners_differ(&prev, &style, self.out.inherits);
        if !same {
            self.out.replace(el, style);
        }
        let input = self.out.set_inputs(el, None, influence);
        if let Some(last) = self.input_path.last_mut() {
            *last = input;
        }
        Some(Visit {
            old: Some(prev),
            old_pseudos: pseudos,
            influence,
            var_change: None,
            shown: false,
            hidden,
            container: false,
            kept: false,
        })
    }

    /// Leaves the elements whose subtrees are finished. Afterwards the stack holds exactly the
    /// flat tree ancestors of a child of `parent` (pre-order keeps them on it).
    fn leave_to(&mut self, parent: Option<lode_dom::NodeId>) {
        while self.stack.depth() > 0 && self.stack.parent() != parent {
            self.stack.leave();
            self.var_path.pop();
            self.extra_path.pop();
            self.id_path.pop();
            self.input_path.pop();
            self.fl_frames.pop();
        }
    }

    /// Computes the style of `el` and everything generated for it, and stores them in the
    /// output (replacing what it had). `None` if `el` is not an element.
    pub(crate) fn visit(&mut self, el: lode_dom::NodeId) -> Option<Visit> {
        crate::values::take_font_units();
        let vp = self.vp;
        let env = self.env;
        let fonts = self.fonts;
        // Start the root with the same basis as a fresh cascade. The cached
        // root size is for descendants and for detecting changes below, never
        // an input to the root's own font size on a later pass.
        let is_root = Some(el) == self.root_el;
        let previous_rem = self.rem;
        let mut rem = if is_root {
            MEDIUM_FONT_SIZE
        } else {
            previous_rem
        };
        // `rlh` on the root's own font-affecting properties refers to the initial values
        // (CSS Values 4 §6.1.2); descendants and the root's other properties use the root's
        // computed line height.
        let previous_rlh = self.rlh;
        let elem_rlh = if is_root {
            root_line_height(fonts, &self.default_style)
        } else {
            previous_rlh
        };
        let mut rlh = elem_rlh;
        let mut generated_bytes = self.generated_bytes;
        let mut auto_dir_budget = self.auto_dir_budget;
        let mut fl_total = self.fl_total;
        let parent_id = self.doc.flat_parent(el);
        self.leave_to(parent_id);
        let Pass {
            doc,
            list,
            palettes,
            feature_values,
            feature_family_index,
            registry,
            sets,
            sibling_index,
            out,
            cq,
            budget,
            hasher,
            input_hasher,
            var_budget,
            stack,
            var_path,
            extra_path,
            fl_frames,
            met_first_line,
            fl_used,
            root_el,
            default_style,
            default_extra,
            spare,
            capped,
            rem_changed,
            rlh_changed,
            share,
            share_cache,
            id_path,
            next_id,
            input_path,
            share_tried,
            share_hits,
            anim,
            starting_left,
            animation_left,
            try_left,
            all_below,
            last_change,
            smil,
            ..
        } = self;
        let data = doc.element(el)?;
        let sheets = &list.sheets[..];
        let palette_rules = FontRules {
            palettes: &palettes[..],
            feature_values: &feature_values[..],
            feature_family_index,
        };
        // An element with animated values neither shares nor is shared (its result is not a
        // function of the cascade inputs alone).
        let animated = anim.and_then(|a| a.get(el));
        let web = doc.web_animations(el);
        // The result id of the parent, when it was visited in this pass (it then is on top).
        let parent_result = id_path.last().copied();
        let shareable = *share
            && web.is_empty()
            && animated.is_none()
            && !anim.is_some_and(|a| a.variables.contains_key(&(el, None)))
            && parent_result.is_some()
            && Some(el) != *root_el
            && !crate::bidi::is_auto(data);
        cq.enter(stack.depth());
        let no_vars = VarMap::default();
        let parent_vars = var_path.last().unwrap_or(&no_vars);
        let info = |parent_lang| ElementInfo::new(doc, el, data, sibling_index, parent_lang);
        stack.enter(el, info, list, &mut *budget);
        let views = stack.views(sets);
        let inline_css = doc.style_attribute(data);
        let mut hint_css = presentational_hint_css(doc, el, data, smil);
        if Some(el) == *root_el {
            root_hints(doc, el, &mut hint_css);
        }
        // Resolve once, before logical declarations are mapped to physical sides.
        // An author direction still wins over this HTML hint.
        if crate::bidi::is_auto(data) {
            hint_css.push_str(
                match crate::bidi::auto_direction(doc, el, &mut auto_dir_budget) {
                    Direction::Rtl => "direction:rtl;",
                    Direction::Ltr => "direction:ltr;",
                },
            );
        }
        // Only form controls have a default size from their presentational hints that
        // `field-sizing: content` replaces.
        let field_sizing = data.namespace == lode_dom::Namespace::Html
            && matches!(data.name.as_str(), "input" | "textarea" | "select");
        // (level, specificity, sheet, rule, declaration index) -> declaration
        let mut matched = views.matching(&mut *budget, None);
        cq.filter(sheets, &mut matched, vp, rem, &*registry, &*hasher);
        let cq_units = cq.units(vp);
        let cq_bits = (cq_units.w.to_bits(), cq_units.h.to_bits());
        let rem_bits = rem.to_bits();
        // What a `::first-line` rule matches, or is in the first line of such an element, has
        // styles besides its own: they are not shared.
        let mut first_line = Vec::new();
        if sets.has_first_line {
            first_line = views.matching(&mut *budget, Some(PseudoElement::FirstLine));
        }
        let has_lines =
            !first_line.is_empty() || fl_frames.last().is_some_and(|frame| frame.is_some());
        let shareable = shareable && !has_lines;
        // An element whose inputs are those of its last visit has the styles of then. Only one
        // whose styles are a function of what is hashed here: see also where they are stored.
        let refusals = var_budget.refusals;
        let own_inputs = input_path.last().filter(|_| {
            animated.is_none()
                && web.is_empty()
                && !anim.is_some_and(|a| a.has_variables(el) || a.has_pseudos(el))
                && Some(el) != *root_el
                && !has_lines
                && !crate::bidi::is_auto(data)
                && doc.layer(el).is_none()
        });
        let mut inputs = HitHasher {
            hasher: *input_hasher,
        };
        inputs.add(PART_SELF, &matched, &sets.sheet_ids);
        (&hint_css, inline_css, rem_bits).hash(&mut inputs.hasher);
        inputs.add_units(cq_units);
        let own_key = own_inputs.map(|&parent| (inputs.finish(), parent));
        if let (
            Some(own_key),
            Some(Inputs {
                result,
                keys: Some(before),
            }),
        ) = (own_key, out.inputs(el))
            && (before.own, before.parent) == own_key
            && let (Some(style), Some(extra), Some(vars)) =
                (out.shared(el), out.extra_of(el), out.vars_of(el))
        {
            let (style, extra, vars) = (style.clone(), extra.clone(), vars.clone());
            cq.push(stack.depth(), el, &style, &vars);
            let mut h = HitHasher {
                hasher: *input_hasher,
            };
            h.add_units(cq.units(vp));
            macro_rules! add {
                ($part:expr, $which:expr) => {{
                    let mut hits = views.matching(&mut *budget, Some($which));
                    cq.filter(sheets, &mut hits, vp, rem, &*registry, &*hasher);
                    h.add($part, &hits, &sets.sheet_ids);
                }};
            }
            add!(PART_BEFORE, PseudoElement::Before);
            add!(PART_AFTER, PseudoElement::After);
            if doc.is_details(el) {
                add!(PART_DETAILS_CONTENT, PseudoElement::DetailsContent);
            }
            if is_file_input(doc, el) {
                add!(PART_FILE_SELECTOR_BUTTON, PseudoElement::FileSelectorButton);
            }
            if style.display.is_list_item() || views.sets.has_marker {
                let mut hits = views.matching(&mut *budget, Some(PseudoElement::Marker));
                cq.filter(sheets, &mut hits, vp, rem, &*registry, &*hasher);
                let author = hits
                    .iter()
                    .any(|hit| sheets[hit.0].origin != Origin::UserAgent);
                if style.display.is_list_item() || author {
                    h.add(PART_MARKER, &hits, &sets.sheet_ids);
                }
            }
            if lode_dom::forms::text_control(doc, el).is_some() {
                add!(PART_PLACEHOLDER, PseudoElement::Placeholder);
            }
            if has_first_letter(style.display) {
                add!(PART_FIRST_LETTER, PseudoElement::FirstLetter);
            }
            for i in 0..sets.highlights.len() {
                add!(PART_HIGHLIGHT, PseudoElement::Highlight(i as u8));
            }
            if sets.has_selection {
                add!(PART_SELECTION, PseudoElement::Selection);
            }
            if sets.has_target_text {
                add!(PART_TARGET_TEXT, PseudoElement::TargetText);
            }
            if h.finish() == before.parts {
                let hidden = style.display == Display::None;
                let mut moves = style.has_motion();
                if moves {
                    capture_before_vars(out, registry, hasher, el, &style);
                    out.set_before_change(el, style);
                }
                for which in [PseudoElement::Before, PseudoElement::After] {
                    moves |= out.keeps_moving_pseudo(el, which);
                }
                if moves {
                    out.note_restyled(el);
                    out.note_transitions();
                }
                out.set_class(el, data.attr("class"));
                *next_id += 1;
                id_path.push(*next_id);
                input_path.push(result);
                var_path.push(vars);
                extra_path.push(extra);
                fl_frames.push(None);
                stack.descend();
                return Some(Visit {
                    old: None,
                    old_pseudos: crate::PseudoSet::default(),
                    influence: false,
                    var_change: None,
                    shown: false,
                    hidden,
                    container: false,
                    kept: true,
                });
            }
            cq.enter(stack.depth());
        }
        let pseudos_before = out.take_pseudos(el);
        let mut parts = HitHasher {
            hasher: *input_hasher,
        };
        // `attr()` reads the element's own attributes and the sibling functions read its
        // position among its siblings: neither is a sharing input, so an element whose cascade
        // uses either is computed on its own (see `ShareEntry`).
        let read_element_data = |matched: &[Hit]| {
            matched.iter().any(|&(si, ri, ..)| {
                let decls = &sheets[si].rules[ri].declarations;
                decls.iter().any(|d| {
                    crate::custom::declaration_uses_attr(d)
                        || crate::custom::declaration_uses_sibling(d)
                })
            })
        };
        let uses_element_data = read_element_data(&matched)
            || inline_css.is_some_and(|s| {
                let t = tokenize(s);
                crate::custom::contains_attr(&t) || crate::custom::contains_sibling(&t)
            });
        let shareable = shareable && !uses_element_data;
        // Whether the generated boxes and parts of the text are a function of the rules hashed.
        let mut plain = !uses_element_data;
        let (parent, pextra) = match parent_id {
            Some(p) if doc.element(p).is_some() => match out.get(p) {
                Some(ps) => (ps, extra_path.last().unwrap_or(&*default_extra)),
                None => (&*default_style, &*default_extra),
            },
            _ => (&*default_style, &*default_extra),
        };
        // Elements in the subtree of an SVG element are inside SVG content, where
        // `zoom` resets to 1 (the outer `<svg>` itself is still scaled by its ancestors).
        let inside_svg = parent_id
            .and_then(|p| doc.element(p))
            .is_some_and(|e| e.namespace == lode_dom::Namespace::Svg);
        // Style sharing: an earlier element with the same inputs (see `ShareEntry`).
        let share_key = parent_result.map(|parent| inputs.below(parent));
        let shared = match (parent_result, share_key) {
            (Some(pid), Some(key)) if shareable => {
                *share_tried += 1;
                share_cache.find(key, |e| {
                    e.parent == pid
                        && e.rem == rem_bits
                        && e.cq == cq_bits
                        && e.matched == matched
                        && e.hints == hint_css
                        && e.inline.as_deref() == inline_css
                        && e.var_used <= var_budget.document_left()
                        // The fallback styles are computed per element from its cascade
                        // values and shared positions are not kept, so do not share them.
                        && e.style.position_try_fallbacks.is_empty()
                })
            }
            _ => None,
        };
        let parent_anim = pextra.anim_inherit.clone();
        let shared_units = shared.is_some_and(|i| share_cache.entries[i].font_units);
        let mut out_inherits = 0;
        let (cascaded, mut style, mut extra, vars, mut result_id, mut share_source) = match shared {
            Some(i) => {
                *share_hits += 1;
                let e = &mut share_cache.entries[i];
                e.used = true;
                let replayed = var_budget.replay(e.var_used);
                debug_assert!(replayed);
                (
                    None,
                    // One allocation for both: a write copies it first.
                    e.style.clone(),
                    e.extra.clone(),
                    e.vars.clone(),
                    e.id,
                    None,
                )
            }
            None => {
                let attr_decls = match inline_css {
                    Some(attr) => parse_declarations(&tokenize(attr), &mut Vec::new()),
                    None => Vec::new(),
                };
                let hints = presentational_hints(&hint_css);
                let (used, refusals, spent) = (
                    var_budget.used,
                    var_budget.refusals,
                    var_budget.document_exhausted(),
                );
                let (mut cascaded, vars, important) = cascade_declarations(
                    sheets,
                    &matched,
                    &sets.layer_keys,
                    (&hints, &attr_decls),
                    field_sizing,
                    &VarEnv {
                        samples: anim.and_then(|a| a.variables.get(&(el, None))),
                        vars: parent_vars,
                        reg: &*registry,
                        parent,
                        rem,
                        rlh: elem_rlh,
                        root: is_root,
                        vp,
                        cq: cq_units,
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                // A result whose substitution had a charge refused depends on the budget left,
                // so it is never shared.
                out_inherits |= inherited_loners(&cascaded);
                let clean =
                    var_budget.refusals == refusals && var_budget.document_exhausted() == spent;
                let var_used = var_budget.used - used;
                // Computed in the allocation it is stored in (see `compute_element_into`).
                let mut style = crate::SharedStyle::new(ComputedStyle::default());
                let extra = compute_element_into(
                    &mut style,
                    &cascaded,
                    parent,
                    pextra,
                    rem,
                    elem_rlh,
                    is_root,
                    vp,
                    cq_units,
                    fonts,
                    palette_rules,
                    false,
                    inside_svg,
                );
                if doc.quirks_mode() && doc.is_html_element(el) {
                    style.quirky_margins =
                        crate::quirks::quirky_margins(&data.name, important.ua_margins);
                }
                // As in other browsers, what places the table does not place what is in it.
                if data.name == "table" && style.text_align.block_side().is_some() {
                    style.text_align = TextAlign::Start;
                }
                style.transition_variables(
                    important.base.as_ref().unwrap_or(&vars),
                    registry,
                    hasher,
                );
                if style.animation.is_some() || !web.is_empty() {
                    out_inherits |= resolve_animations(
                        &mut style,
                        &mut cascaded,
                        &important,
                        &views,
                        &VarEnv {
                            samples: None,
                            vars: &vars,
                            reg: &*registry,
                            parent,
                            rem,
                            rlh: elem_rlh,
                            root: is_root,
                            vp,
                            cq: cq_units,
                            fonts,
                            env,
                            doc,
                            el,
                            sibling_index,
                        },
                        pextra,
                        palette_rules,
                        hasher,
                        var_budget,
                        animation_left,
                        false,
                        web,
                        None,
                    );
                }
                *next_id += 1;
                let source = (shareable && clean && style.animation.is_none()).then_some(var_used);
                (Some(cascaded), style, extra, vars, *next_id, source)
            }
        };
        // `font-size: math` scales with `math-depth`, which an animation or transition may
        // change below: keep the parent style (only then) to recompute the size.
        let math_parent = (cascaded.as_ref().is_some_and(|c| {
            matches!(
                act(c, Prop::FontSize),
                Act::Value(Value::FontSize(FontSizeValue::Math))
            )
        }))
        .then(|| parent.clone());
        // Most have the one that was computed. Writing it would copy a shared style.
        let display = own_display(doc, el, style.display, env.scripting);
        if display != style.display {
            style.display = display;
            // It follows from the name of the element, which others with its rules need not have.
            share_source = None;
            *next_id += 1;
            result_id = *next_id;
        }
        if data.namespace == lode_dom::Namespace::MathMl && data.name == "mspace" {
            let ctx = Ctx::with_ratios(style.font_size, rem, vp, unit_ratios(fonts, &style))
                .with_cq(cq_units);
            style.math_space_ascent = math_space_ascent(data, &ctx);
        }
        let replaced = is_replaced_element(doc, el, inside_svg);
        if replaced != style.replaced {
            style.replaced = replaced;
            // It follows from the name of the element, like `display` above.
            share_source = None;
            *next_id += 1;
            result_id = *next_id;
        }
        // A native check box or radio button has no room for a frame of its own.
        let no_padding = || Edges::all(LengthPercentage::Px(0.0));
        if data.name == "input"
            && (style.border_width != Edges::default() || style.padding != no_padding())
            && style.appearance.draws_native()
            && lode_dom::forms::is_check(data)
        {
            style.border_width = Edges::default();
            style.border_style = Edges::all(BorderStyle::None);
            style.padding = no_padding();
            share_source = None;
        }
        if lode_dom::forms::text_control(doc, el) == Some(false) {
            style.overflow_clip_box = OverflowClipBox::TextField;
            share_source = None;
        }
        if is_root {
            style.display = root_display(style.display);
            if previous_rem != style.font_size {
                *rem_changed = true;
            }
            rem = style.font_size;
            // The root's normal line height is measured from its first available font. Elements
            // using `lh` or `rlh` already record the font-unit dependency themselves, so a page
            // without line units is not restyled when a font arrives.
            let root_lh = root_line_height(fonts, &style);
            if previous_rlh != root_lh {
                *rlh_changed = true;
            }
            rlh = root_lh;
        }
        // Position try fallback options: each gets the element's cascaded values with its
        // `@position-try` rule's declarations applied and its try tactics flipped, computed
        // once here for layout to try when the base position does not fit.
        let mut try_styles: Vec<crate::SharedStyle> = Vec::new();
        if let Some(base) = cascaded.as_ref()
            && !style.position_try_fallbacks.is_empty()
        {
            let fallbacks = style.position_try_fallbacks.clone();
            let ctx = Ctx::with_ratios(style.font_size, rem, vp, unit_ratios(fonts, &style))
                .with_cq(cq_units)
                .with_lh(line_height_px(fonts, &style))
                .with_rlh(rlh);
            let rc = RegCtx {
                reg: &*registry,
                ctx: Some(ctx),
                env,
                attrs: Some((doc, el)),
                siblings: Some(sibling_index),
                vp,
            };
            let flow = crate::logical::flow_index(style.writing_mode, style.direction);
            for f in fallbacks.iter() {
                if *try_left == 0 {
                    *capped = true;
                    break;
                }
                if f.name.is_none() && f.tactic.is_none() {
                    continue;
                }
                *try_left -= 1;
                let mut c2 = base.clone();
                let mut try_vars = vars.clone();
                let decls = match &f.name {
                    Some(name) => match views.position_try(name) {
                        Some(decls) => Some(decls),
                        // A name with no matching `@position-try` rule adds no option.
                        None => continue,
                    },
                    None => None,
                };
                if let Some(decls) = decls {
                    let custom: Vec<(&Arc<str>, &CustomValue)> = decls
                        .iter()
                        .filter(|d| !d.important)
                        .filter_map(|d| match &d.kind {
                            DeclKind::Custom(n, v) => Some((n, v)),
                            _ => None,
                        })
                        .collect();
                    if !custom.is_empty() {
                        try_vars = compute_element_vars(
                            &vars,
                            &vars,
                            &custom,
                            &rc,
                            hasher,
                            &mut *var_budget,
                        );
                    }
                    let mut pending_cache: PendingCache = Vec::new();
                    let mut started = false;
                    for d in decls {
                        // §6.4: `!important` and properties other than the accepted
                        // `@position-try` properties are invalid and ignored.
                        if d.important {
                            continue;
                        }
                        match &d.kind {
                            DeclKind::Longhand(p, v) => {
                                if position_try_allows(*p) {
                                    c2[*p as usize] = Some(v.clone());
                                }
                            }
                            DeclKind::Logical(flows) => {
                                let Some(k) = flows.get(flow) else { continue };
                                match k {
                                    DeclKind::Longhand(p, v) if position_try_allows(*p) => {
                                        c2[*p as usize] = Some(v.clone());
                                    }
                                    DeclKind::Pending(p, pending) if position_try_allows(*p) => {
                                        if !started {
                                            var_budget.start_element();
                                            started = true;
                                        }
                                        let v = resolve_pending(
                                            *p,
                                            pending,
                                            &try_vars,
                                            &rc,
                                            hasher,
                                            &mut *var_budget,
                                            &mut pending_cache,
                                        );
                                        c2[*p as usize] = Some(v);
                                    }
                                    _ => {}
                                }
                            }
                            DeclKind::Pending(p, pending) if position_try_allows(*p) => {
                                if !started {
                                    var_budget.start_element();
                                    started = true;
                                }
                                let v = resolve_pending(
                                    *p,
                                    pending,
                                    &try_vars,
                                    &rc,
                                    hasher,
                                    &mut *var_budget,
                                    &mut pending_cache,
                                );
                                c2[*p as usize] = Some(v);
                            }
                            DeclKind::Custom(..) | DeclKind::Pending(..) => {}
                        }
                    }
                }
                let mut fs = ComputedStyle::default();
                compute_element_into(
                    &mut fs,
                    &c2,
                    parent,
                    pextra,
                    rem,
                    elem_rlh,
                    is_root,
                    vp,
                    cq_units,
                    fonts,
                    palette_rules,
                    false,
                    inside_svg,
                );
                spare.give(c2);
                fs.replaced = is_replaced_element(doc, el, inside_svg);
                if !f.tactic.is_none() {
                    apply_try_tactic(&mut fs, f.tactic);
                }
                try_styles.push(crate::SharedStyle::new(fs));
            }
        }
        if !try_styles.is_empty() {
            share_source = None;
        }
        // The starting style (CSS Transitions 2 §3.3: "the after-change style with
        // @starting-style rules applied in addition", which "inherits from the parent's
        // after-change style just like after-change style does"), for `Transitions::after_style`
        // to use when the element has no before-change style. Only for an element with a
        // transition style that an `@starting-style` rule matches: one more cascade at most.
        let starting = if sets.has_starting && style.transition.is_some() && *starting_left > 0 {
            let mut hits = views.matching_starting(&mut *budget, None);
            cq.filter(sheets, &mut hits, vp, rem, &*registry, &*hasher);
            if hits.is_empty() {
                None
            } else {
                *starting_left -= 1;
                hits.extend_from_slice(&matched);
                hits.sort_unstable();
                let attr_decls = match inline_css {
                    Some(attr) => parse_declarations(&tokenize(attr), &mut Vec::new()),
                    None => Vec::new(),
                };
                let hints = presentational_hints(&hint_css);
                let (sc, _, _) = cascade_declarations(
                    sheets,
                    &hits,
                    &sets.layer_keys,
                    (&hints, &attr_decls),
                    field_sizing,
                    &VarEnv {
                        samples: None,
                        vars: parent_vars,
                        reg: &*registry,
                        parent,
                        rem,
                        rlh: elem_rlh,
                        root: is_root,
                        vp,
                        cq: cq_units,
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                let mut ss = crate::SharedStyle::new(ComputedStyle::default());
                compute_element_into(
                    &mut ss,
                    &sc,
                    parent,
                    pextra,
                    rem,
                    elem_rlh,
                    is_root,
                    vp,
                    cq_units,
                    fonts,
                    palette_rules,
                    false,
                    inside_svg,
                );
                // The root's box is blockified in its starting style too (the other display
                // fix-ups, of floats and out-of-flow boxes, are in `compute_element_into`).
                ss.display = own_display(doc, el, ss.display, env.scripting);
                ss.replaced = is_replaced_element(doc, el, inside_svg);
                if Some(el) == *root_el {
                    ss.display = root_display(ss.display);
                }
                inherit_after_change(&mut ss, &sc, parent_anim.as_deref().map(Vec::as_slice));
                spare.give(sc);
                Some(ss)
            }
        } else {
            None
        };
        out.set_starting(el, starting);
        out.inherits |= out_inherits;
        out.note_sampled_variables(el, anim.is_some_and(|a| a.has_variables(el)));
        // The animations origin: running transitions replace their properties' values, and the
        // after-change values they replace are kept for `Transitions::after_style`.
        let noted = style.has_motion() || out.get(el).is_some_and(|p| p.has_motion());
        if noted {
            out.note_restyled(el);
        }
        // The generated boxes that had a transition style: the element is examined for them.
        let mut pseudo_noted = crate::transition::TRANSITION_PSEUDOS
            .into_iter()
            .any(|w| pseudos_before.get(w).is_some_and(|s| s.has_motion()));
        if style.has_motion() {
            out.note_transitions();
            // The before-change style (the stored one, with the animated values of the last
            // frame), for a transition that only the new style declares.
            if let Some(prev) = out.shared(el) {
                let prev = prev.clone();
                out.set_before_change(el, prev);
            }
            capture_before_vars(out, registry, hasher, el, &style);
        }
        if animated.is_none() && parent_anim.is_none() {
            out.clear_anim_base(el);
        } else {
            // The after-change values the animated ones replace: of the properties this element
            // inherits from an animated parent, the parent's after-change value (a shared style
            // came from an element with the same parent and declarations, so its extra says
            // the same), else the computed value before the animated one is written.
            let mut base: Vec<(Prop, crate::AnimValue)> = match (&cascaded, &parent_anim) {
                (Some(c), Some(pa)) => pa
                    .iter()
                    .filter(|(p, _)| matches!(act(c, *p), Act::Inherit))
                    .cloned()
                    .collect(),
                (None, _) => extra.anim_inherit.as_deref().cloned().unwrap_or_default(),
                (Some(_), None) => Vec::new(),
            };
            for (p, v) in animated.into_iter().flatten() {
                if !base.iter().any(|(q, _)| q == p)
                    && let Some(b) = crate::transition::read(&style, *p)
                {
                    base.push((*p, b));
                }
                crate::transition::write(&mut style, *p, v);
            }
            let down: Vec<_> = base
                .iter()
                .filter(|(p, _)| p.is_inherited())
                .cloned()
                .collect();
            extra.anim_inherit = (!down.is_empty()).then(|| Arc::new(down));
            if base.is_empty() {
                out.clear_anim_base(el);
            } else {
                out.set_anim_base(el, base);
            }
        }
        // An animated size is the one that was written.
        if let (Some(cascaded), Some(parent)) = (cascaded.as_ref(), math_parent.as_ref())
            && !(animated.into_iter().flatten()).any(|(p, _)| *p == Prop::FontSize)
        {
            recompute_math_font_size(
                &mut style, &extra, cascaded, parent, rem, elem_rlh, vp, cq_units, fonts,
            );
        }
        // The element is a query container for its pseudo-elements and descendants.
        cq.push(stack.depth(), el, &style, &vars);
        parts.add_units(cq.units(vp));
        // `::first-line` (CSS Pseudo-Elements 4 §2.1): only the properties that apply to it are
        // cascaded. A block container with rules starts a context; inline elements and the plain
        // blocks that continue the first line derive their first-line style from their parent's
        // (their own declarations win over what the first line gives them).
        let mut own_first_line = None;
        if !first_line.is_empty() && is_block_container(style.display) {
            cq.filter(sheets, &mut first_line, vp, rem, &*registry, &*hasher);
            if !first_line.is_empty() {
                let (mut pc, _, _) = cascade_declarations(
                    sheets,
                    &first_line,
                    &sets.layer_keys,
                    (&[], &[]),
                    false,
                    &VarEnv {
                        samples: None,
                        vars: &vars,
                        reg: &*registry,
                        parent: &style,
                        rem,
                        rlh,
                        root: false,
                        vp,
                        cq: cq.units(vp),
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                let mut allowed = spare.take();
                for p in &FIRST_LINE_PROPS {
                    allowed[*p as usize] = pc[*p as usize].take();
                }
                spare.give(pc);
                own_first_line = Some(allowed);
                *met_first_line = true;
            }
        }
        let parent_frame = fl_frames.last().and_then(|f| f.as_ref());
        let mut is_first_line_root = false;
        let frame = if let Some(allowed) = own_first_line {
            if fl_total < MAX_FIRST_LINE_TOTAL {
                fl_total += 1;
                fl_used.push(1);
                is_first_line_root = true;
                let (fs, fx) = compute_element(
                    &allowed,
                    &style,
                    &extra,
                    rem,
                    rlh,
                    false,
                    vp,
                    cq.units(vp),
                    fonts,
                    palette_rules,
                );
                Some(Box::new(FirstLineFrame {
                    style: fs,
                    extra: fx,
                    decls: std::rc::Rc::new(allowed),
                    root: fl_used.len() - 1,
                }))
            } else {
                None
            }
        } else if let Some(pf) = parent_frame {
            // A shared result has no cascaded values, but nothing is shared in a first line.
            let inline = style.display == Display::Inline && cascaded.is_some();
            let block = style.display == Display::Block
                && style.float == Float::None
                && !matches!(style.position, Position::Absolute | Position::Fixed);
            if (inline || block)
                && fl_total < MAX_FIRST_LINE_TOTAL
                && fl_used[pf.root] < MAX_FIRST_LINE_PER_ROOT
            {
                fl_total += 1;
                fl_used[pf.root] += 1;
                let (fs, fx) = if let Some(cascaded) = cascaded.as_ref().filter(|_| inline) {
                    compute_element(
                        cascaded,
                        &pf.style,
                        &pf.extra,
                        rem,
                        rlh,
                        false,
                        vp,
                        cq.units(vp),
                        fonts,
                        palette_rules,
                    )
                } else {
                    compute_element(
                        &pf.decls,
                        &style,
                        &extra,
                        rem,
                        rlh,
                        false,
                        vp,
                        cq.units(vp),
                        fonts,
                        palette_rules,
                    )
                };
                Some(Box::new(FirstLineFrame {
                    style: fs,
                    extra: fx,
                    decls: pf.decls.clone(),
                    root: pf.root,
                }))
            } else {
                None
            }
        } else {
            None
        };
        if let Some(f) = &frame {
            out.set_first_line(el, f.style.clone(), is_first_line_root);
        }
        // Generated boxes: `::before` and `::after` inherit from this element's style. Their
        // after-change values are recorded again below, when they are animated.
        out.clear_pseudo_anim_bases(el);
        out.clear_pseudo_hidden(el);
        out.clear_boxless(el);
        for which in [
            PseudoElement::Before,
            PseudoElement::After,
            PseudoElement::Backdrop,
        ] {
            if which == PseudoElement::Backdrop && doc.layer(el).is_none() {
                continue;
            }
            let mut matched = views.matching(&mut *budget, Some(which));
            cq.filter(sheets, &mut matched, vp, rem, &*registry, &*hasher);
            let part = match which {
                PseudoElement::Before => PART_BEFORE,
                _ => PART_AFTER,
            };
            parts.add(part, &matched, &sets.sheet_ids);
            if matched.is_empty() {
                continue;
            }
            plain &= !read_element_data(&matched);
            let (mut pc, pvars, important) = cascade_declarations(
                sheets,
                &matched,
                &sets.layer_keys,
                (&[], &[]),
                false,
                &VarEnv {
                    samples: anim.and_then(|a| a.variables.get(&(el, Some(which)))),
                    vars: &vars,
                    reg: &*registry,
                    parent: &style,
                    rem,
                    rlh,
                    root: false,
                    vp,
                    cq: cq.units(vp),
                    fonts,
                    env,
                    doc,
                    el,
                    sibling_index,
                },
                &*hasher,
                &mut *var_budget,
                &mut *spare,
            );
            let (mut ps, _) = compute_element(
                &pc,
                &style,
                &extra,
                rem,
                rlh,
                false,
                vp,
                cq.units(vp),
                fonts,
                palette_rules,
            );
            ps.transition_variables(important.base.as_ref().unwrap_or(&pvars), registry, hasher);
            // As for the element itself (see below); its transitions are noted without a visit.
            plain &= ps.animation.is_none() && !(sets.has_starting && ps.transition.is_some());
            out.pseudo_inherits |= inherited_loners(&pc);
            if ps.animation.is_some() {
                out.pseudo_inherits |= resolve_animations(
                    &mut ps,
                    &mut pc,
                    &important,
                    &views,
                    &VarEnv {
                        samples: None,
                        vars: &pvars,
                        reg: &*registry,
                        parent: &style,
                        rem,
                        rlh,
                        root: false,
                        vp,
                        cq: cq.units(vp),
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &extra,
                    palette_rules,
                    hasher,
                    var_budget,
                    animation_left,
                    false,
                    web,
                    Some(which),
                );
            }

            if which == PseudoElement::Backdrop {
                spare.give(pc);
                out.keep_pseudo(el, which, ps, pseudos_before.get(which));
                continue;
            }
            // `content: none` (an empty list) generates no box either.
            let Some(items) = ps.content.as_ref().filter(|i| !i.is_empty()) else {
                spare.give(pc);
                out.set_boxless(el, which, ps);
                continue;
            };
            // Static text counts by its length; every computed item (counter, attribute,
            // quote) is charged a flat amount, as its text is only known at box generation.
            let cost: usize = items.iter().map(content_cost).sum();
            if generated_bytes.saturating_add(cost) > MAX_GENERATED_BYTES {
                *capped = true;
            }
            // A box set to `display: none` stays generated while a `display` transition with
            // `allow-discrete` hides it: its animated `display` (the shown value) applies below.
            let hidden =
                ps.display == Display::None && !anim.is_some_and(|a| a.shows_pseudo(el, which));
            if hidden || generated_bytes.saturating_add(cost) > MAX_GENERATED_BYTES {
                // Without a box: its style is noted for `Transitions::after_style` when it can
                // start hiding with a `display` transition (with the box it had before).
                if hidden
                    && generated_bytes.saturating_add(cost) <= MAX_GENERATED_BYTES
                    && ps
                        .transition
                        .as_deref()
                        .is_some_and(|t| t.hides_discretely())
                {
                    out.note_transitions();
                    if let Some(prev) = pseudos_before.get(which) {
                        out.set_pseudo_before_change(el, which, prev.clone());
                    }
                    // Its after-change style: what it inherits from an animated element is the
                    // element's after-change value, not the animated one.
                    inherit_after_change(
                        &mut ps,
                        &pc,
                        extra.anim_inherit.as_deref().map(Vec::as_slice),
                    );
                    out.set_pseudo_hidden(el, which, crate::SharedStyle::new(ps));
                    pseudo_noted = true;
                    plain = false;
                } else {
                    out.set_boxless(el, which, ps);
                }
                spare.give(pc);
                continue;
            }
            generated_bytes += cost;
            if let Some(f) = &frame {
                let (mut fps, _) = compute_element(
                    &pc,
                    &f.style,
                    &f.extra,
                    rem,
                    rlh,
                    false,
                    vp,
                    cq.units(vp),
                    fonts,
                    palette_rules,
                );
                // Layout uses a second style for generated text on the first
                // line. Apply the same running values without creating a second
                // transition record or overwriting its after-change values.
                if let Some(values) = anim.and_then(|a| a.get_pseudo(el, which)) {
                    for (prop, value) in values {
                        crate::transition::write(&mut fps, *prop, value);
                    }
                }
                out.set_first_line_pseudo(el, which, fps);
            }
            let starting = starting_pseudo(
                (&views, &mut *budget),
                (which, &matched, &ps, &style, &extra),
                (
                    sheets,
                    palette_rules,
                    &mut *cq,
                    vp,
                    rem,
                    rlh,
                    fonts,
                    env,
                    doc,
                    el,
                    sibling_index,
                ),
                (&vars, &*registry, &*hasher, &mut *var_budget, &mut *spare),
                &mut *starting_left,
                None,
            );
            out.set_pseudo_starting(el, which, starting);
            pseudo_noted |= animate_pseudo(
                out,
                *anim,
                (el, which),
                (&mut ps, &pc, &extra),
                pseudos_before.get(which),
            );
            spare.give(pc);
            out.keep_pseudo(el, which, ps, pseudos_before.get(which));
        }
        // `::details-content` (CSS Pseudo-Elements 4 §3.3): the wrapper of a `details`
        // element's non-summary children. It inherits from the details element and every
        // property supported by the engine applies (display, background, margins, custom
        // properties, ...). Present for every HTML `details`, closed or open; the UA sheet
        // hides it while closed with `content-visibility`.
        if doc.is_details(el) {
            let mut matched = views.matching(&mut *budget, Some(PseudoElement::DetailsContent));
            cq.filter(sheets, &mut matched, vp, rem, &*registry, &*hasher);
            parts.add(PART_DETAILS_CONTENT, &matched, &sets.sheet_ids);
            plain &= !read_element_data(&matched);
            if !matched.is_empty() {
                let (pc, _, _) = cascade_declarations(
                    sheets,
                    &matched,
                    &sets.layer_keys,
                    (&[], &[]),
                    false,
                    &VarEnv {
                        samples: None,
                        vars: &vars,
                        reg: &*registry,
                        parent: &style,
                        rem,
                        rlh,
                        root: false,
                        vp,
                        cq: cq.units(vp),
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                out.pseudo_inherits |= inherited_loners(&pc);
                let (ps, _) = compute_element(
                    &pc,
                    &style,
                    &extra,
                    rem,
                    rlh,
                    false,
                    vp,
                    cq.units(vp),
                    fonts,
                    palette_rules,
                );
                spare.give(pc);
                plain &= !ps.has_motion() && ps.animation.is_none();
                out.keep_pseudo(
                    el,
                    PseudoElement::DetailsContent,
                    ps,
                    pseudos_before.get(PseudoElement::DetailsContent),
                );
            }
        }
        // `::file-selector-button` of a file input (CSS Pseudo-Elements 4 §3.5): the button
        // inside the input's box. It inherits from the input and every supported property
        // applies; the UA sheet supplies the default button look and its disabled state.
        if is_file_input(doc, el) {
            let mut matched = views.matching(&mut *budget, Some(PseudoElement::FileSelectorButton));
            cq.filter(sheets, &mut matched, vp, rem, &*registry, &*hasher);
            parts.add(PART_FILE_SELECTOR_BUTTON, &matched, &sets.sheet_ids);
            plain &= !read_element_data(&matched);
            if !matched.is_empty() {
                let (pc, _, _) = cascade_declarations(
                    sheets,
                    &matched,
                    &sets.layer_keys,
                    (&[], &[]),
                    false,
                    &VarEnv {
                        samples: None,
                        vars: &vars,
                        reg: &*registry,
                        parent: &style,
                        rem,
                        rlh,
                        root: false,
                        vp,
                        cq: cq.units(vp),
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                out.pseudo_inherits |= inherited_loners(&pc);
                let (ps, _) = compute_element(
                    &pc,
                    &style,
                    &extra,
                    rem,
                    rlh,
                    false,
                    vp,
                    cq.units(vp),
                    fonts,
                    palette_rules,
                );
                spare.give(pc);
                plain &= !ps.has_motion() && ps.animation.is_none();
                out.keep_pseudo(
                    el,
                    PseudoElement::FileSelectorButton,
                    ps,
                    pseudos_before.get(PseudoElement::FileSelectorButton),
                );
            }
        }
        // The marker of a list item (CSS Lists 3 §3.1): only the properties that apply to
        // `::marker` are cascaded; it inherits the supported inherited properties from the
        // list item and every other property keeps its initial value.
        let list_item = style.display.is_list_item();
        if list_item || views.sets.has_marker {
            let mut matched = views.matching(&mut *budget, Some(PseudoElement::Marker));
            cq.filter(sheets, &mut matched, vp, rem, &*registry, &*hasher);
            let author_marker = matched
                .iter()
                .any(|h| sheets[h.0].origin != Origin::UserAgent);
            if list_item || author_marker {
                parts.add(PART_MARKER, &matched, &sets.sheet_ids);
                plain &= !read_element_data(&matched);
            }
            if author_marker && !matched.is_empty() {
                let (mut pc, pvars, important) = cascade_declarations(
                    sheets,
                    &matched,
                    &sets.layer_keys,
                    (&[], &[]),
                    false,
                    &VarEnv {
                        samples: anim
                            .and_then(|a| a.variables.get(&(el, Some(PseudoElement::Marker)))),
                        vars: &vars,
                        reg: &*registry,
                        parent: &style,
                        rem,
                        rlh,
                        root: false,
                        vp,
                        cq: cq.units(vp),
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                let mut allowed = spare.take();
                restrict_marker_display(&mut pc);
                for p in ALL_PROPS {
                    allowed[p as usize] = if MARKER_PROPS.contains(&p) {
                        pc[p as usize].take()
                    } else {
                        // Only the properties that apply to `::marker` inherit or take
                        // author values; the rest stay at their initial value.
                        Some(DeclValue::Initial)
                    };
                }
                spare.give(pc);
                let (mut ps, _) = compute_element(
                    &allowed,
                    &style,
                    &extra,
                    rem,
                    rlh,
                    false,
                    vp,
                    cq.units(vp),
                    fonts,
                    palette_rules,
                );
                ps.transition_variables(
                    important.base.as_ref().unwrap_or(&pvars),
                    registry,
                    hasher,
                );
                plain &= !ps.has_motion() && ps.animation.is_none();
                if ps.animation.is_some() {
                    resolve_animations(
                        &mut ps,
                        &mut allowed,
                        &important,
                        &views,
                        &VarEnv {
                            samples: None,
                            vars: &pvars,
                            reg: &*registry,
                            parent: &style,
                            rem,
                            rlh,
                            root: false,
                            vp,
                            cq: cq.units(vp),
                            fonts,
                            env,
                            doc,
                            el,
                            sibling_index,
                        },
                        &extra,
                        palette_rules,
                        hasher,
                        var_budget,
                        animation_left,
                        true,
                        web,
                        Some(PseudoElement::Marker),
                    );
                }

                let starting = starting_pseudo(
                    (&views, &mut *budget),
                    (PseudoElement::Marker, &matched, &ps, &style, &extra),
                    (
                        sheets,
                        palette_rules,
                        &mut *cq,
                        vp,
                        rem,
                        rlh,
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    ),
                    (&vars, &*registry, &*hasher, &mut *var_budget, &mut *spare),
                    &mut *starting_left,
                    Some(&MARKER_PROPS),
                );
                out.set_pseudo_starting(el, PseudoElement::Marker, starting);
                pseudo_noted |= animate_pseudo(
                    out,
                    *anim,
                    (el, PseudoElement::Marker),
                    (&mut ps, &allowed, &extra),
                    pseudos_before.get(PseudoElement::Marker),
                );
                spare.give(allowed);
                let cost: usize = ps
                    .content
                    .iter()
                    .flat_map(|i| i.iter())
                    .map(content_cost)
                    .sum();
                if generated_bytes.saturating_add(cost) > MAX_GENERATED_BYTES {
                    *capped = true;
                    // Over the document cap: the marker falls back to its default content.
                    ps.content = None;
                } else {
                    generated_bytes += cost;
                }
                out.keep_pseudo(
                    el,
                    PseudoElement::Marker,
                    ps,
                    pseudos_before.get(PseudoElement::Marker),
                );
            }
        }
        // `::placeholder` of a text field or `textarea` (CSS Pseudo-Elements 4 §3.4): the
        // first-line properties and opacity are cascaded; it inherits from the control.
        if lode_dom::forms::text_control(doc, el).is_some() {
            let mut matched = views.matching(&mut *budget, Some(PseudoElement::Placeholder));
            cq.filter(sheets, &mut matched, vp, rem, &*registry, &*hasher);
            parts.add(PART_PLACEHOLDER, &matched, &sets.sheet_ids);
            plain &= !read_element_data(&matched);
            if !matched.is_empty() {
                let (mut pc, _, _) = cascade_declarations(
                    sheets,
                    &matched,
                    &sets.layer_keys,
                    (&[], &[]),
                    false,
                    &VarEnv {
                        samples: None,
                        vars: &vars,
                        reg: &*registry,
                        parent: &style,
                        rem,
                        rlh,
                        root: false,
                        vp,
                        cq: cq.units(vp),
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                let mut allowed = spare.take();
                for p in FIRST_LINE_PROPS.into_iter().chain([Prop::Opacity]) {
                    allowed[p as usize] = pc[p as usize].take();
                }
                spare.give(pc);
                let (ps, _) = compute_element(
                    &allowed,
                    &style,
                    &extra,
                    rem,
                    rlh,
                    false,
                    vp,
                    cq.units(vp),
                    fonts,
                    palette_rules,
                );
                spare.give(allowed);
                out.keep_pseudo(
                    el,
                    PseudoElement::Placeholder,
                    ps,
                    pseudos_before.get(PseudoElement::Placeholder),
                );
            }
        }
        // `::first-letter` of a block container (CSS Pseudo-Elements 4 §2.2): only the properties
        // that apply to it are cascaded. Its style is relative to the element; layout re-bases
        // the inherited ones on the innermost inline ancestor of the letter.
        if has_first_letter(style.display) {
            let mut matched = views.matching(&mut *budget, Some(PseudoElement::FirstLetter));
            cq.filter(sheets, &mut matched, vp, rem, &*registry, &*hasher);
            parts.add(PART_FIRST_LETTER, &matched, &sets.sheet_ids);
            plain &= !read_element_data(&matched);
            if !matched.is_empty() {
                let (mut pc, _, _) = cascade_declarations(
                    sheets,
                    &matched,
                    &sets.layer_keys,
                    (&[], &[]),
                    false,
                    &VarEnv {
                        samples: None,
                        vars: &vars,
                        reg: &*registry,
                        parent: &style,
                        rem,
                        rlh,
                        root: false,
                        vp,
                        cq: cq.units(vp),
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                let mut allowed = spare.take();
                let mut declared = Vec::new();
                for p in &FIRST_LETTER_PROPS {
                    if let Some(v) = pc[*p as usize].take() {
                        allowed[*p as usize] = Some(v);
                        declared.push(*p);
                    }
                }
                let (ps, _) = compute_element_letter(
                    &allowed,
                    &style,
                    &extra,
                    rem,
                    rlh,
                    false,
                    vp,
                    cq.units(vp),
                    fonts,
                    palette_rules,
                );
                // On the first line the letter inherits from the first-line style.
                let in_line = frame.as_ref().map(|f| {
                    compute_element_letter(
                        &allowed,
                        &f.style,
                        &f.extra,
                        rem,
                        rlh,
                        false,
                        vp,
                        cq.units(vp),
                        fonts,
                        palette_rules,
                    )
                    .0
                });
                spare.give(pc);
                spare.give(allowed);
                out.set_first_letter(el, ps, in_line, declared);
            }
        }
        // A named highlight shares the normal cascade but cannot change layout.
        for i in 0..sets.highlights.len() {
            if out.highlights.len() >= 4096 && !out.highlights.contains_key(&el) {
                break;
            }
            let mut matched = views.matching(&mut *budget, Some(PseudoElement::Highlight(i as u8)));
            cq.filter(sheets, &mut matched, vp, rem, &*registry, &*hasher);
            parts.add(PART_HIGHLIGHT, &matched, &sets.sheet_ids);
            plain &= !read_element_data(&matched);
            if !matched.is_empty() {
                let (mut pc, _, _) = cascade_declarations(
                    sheets,
                    &matched,
                    &sets.layer_keys,
                    (&[], &[]),
                    false,
                    &VarEnv {
                        samples: None,
                        vars: &vars,
                        reg: &*registry,
                        parent: &style,
                        rem,
                        rlh,
                        root: false,
                        vp,
                        cq: cq.units(vp),
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                let mut allowed = spare.take();

                for prop in [
                    Prop::Color,
                    Prop::BackgroundColor,
                    Prop::TextDecorationLine,
                    Prop::TextDecorationStyle,
                    Prop::TextDecorationColor,
                    Prop::TextDecorationThickness,
                    Prop::TextShadow,
                ] {
                    allowed[prop as usize] = pc[prop as usize].take();
                }
                spare.give(pc);
                let (ps, _) = compute_element(
                    &allowed,
                    &style,
                    &extra,
                    rem,
                    rlh,
                    false,
                    vp,
                    cq.units(vp),
                    fonts,
                    palette_rules,
                );
                let has = |p: Prop| allowed[p as usize].is_some();
                let mark = crate::HighlightStyle {
                    color: has(Prop::Color).then_some(ps.color),
                    background: has(Prop::BackgroundColor).then_some(ps.background_color),
                    decoration: has(Prop::TextDecorationLine).then_some((
                        ps.text_decoration_line,
                        ps.text_decoration_color,
                        ps.text_decoration_style,
                        ps.text_decoration_thickness,
                    )),
                    shadows: has(Prop::TextShadow).then_some(ps.text_shadow),
                };
                spare.give(allowed);
                out.highlights
                    .entry(el)
                    .or_default()
                    .push((sets.highlights[i].clone(), std::sync::Arc::new(mark)));
            }
        }
        // `::selection` (CSS Pseudo-Elements 4 §3.2): only `color` and `background-color` apply.
        // Its colours are stored as declared; the engine inherits them down the tree.
        if sets.has_selection {
            let mut matched = views.matching(&mut *budget, Some(PseudoElement::Selection));
            cq.filter(sheets, &mut matched, vp, rem, &*registry, &*hasher);
            parts.add(PART_SELECTION, &matched, &sets.sheet_ids);
            plain &= !read_element_data(&matched);
            if !matched.is_empty() {
                let (mut pc, _, _) = cascade_declarations(
                    sheets,
                    &matched,
                    &sets.layer_keys,
                    (&[], &[]),
                    false,
                    &VarEnv {
                        samples: None,
                        vars: &vars,
                        reg: &*registry,
                        parent: &style,
                        rem,
                        rlh,
                        root: false,
                        vp,
                        cq: cq.units(vp),
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                let mut allowed = spare.take();
                let shadows = pc[Prop::TextShadow as usize].take();
                let has_shadows = shadows.is_some();
                allowed[Prop::TextShadow as usize] = shadows;
                let color = pc[Prop::Color as usize].take();
                let background = pc[Prop::BackgroundColor as usize].take();
                let (has_color, has_background) = (color.is_some(), background.is_some());
                allowed[Prop::Color as usize] = color;
                allowed[Prop::BackgroundColor as usize] = background;
                spare.give(pc);
                let (ps, _) = compute_element(
                    &allowed,
                    &style,
                    &extra,
                    rem,
                    rlh,
                    false,
                    vp,
                    cq.units(vp),
                    fonts,
                    palette_rules,
                );
                spare.give(allowed);
                out.set_selection(
                    el,
                    SelectionStyle {
                        shadows: has_shadows.then(|| ps.text_shadow.into()),
                        color: has_color.then_some(ps.color),
                        background_color: has_background.then_some(ps.background_color),
                    },
                );
            }
        }
        // `::target-text`: the highlight pseudo-element of a `#:~:text=` passage. The same
        // highlight properties as a named highlight apply; the engine inherits them down the
        // tree and falls back to the default passage colours.
        if sets.has_target_text {
            let mut matched = views.matching(&mut *budget, Some(PseudoElement::TargetText));
            cq.filter(sheets, &mut matched, vp, rem, &*registry, &*hasher);
            parts.add(PART_TARGET_TEXT, &matched, &sets.sheet_ids);
            plain &= !read_element_data(&matched);
            if !matched.is_empty() {
                let (mut pc, _, _) = cascade_declarations(
                    sheets,
                    &matched,
                    &sets.layer_keys,
                    (&[], &[]),
                    false,
                    &VarEnv {
                        samples: None,
                        vars: &vars,
                        reg: &*registry,
                        parent: &style,
                        rem,
                        rlh,
                        root: false,
                        vp,
                        cq: cq.units(vp),
                        fonts,
                        env,
                        doc,
                        el,
                        sibling_index,
                    },
                    &*hasher,
                    &mut *var_budget,
                    &mut *spare,
                );
                let mut allowed = spare.take();
                for prop in [
                    Prop::Color,
                    Prop::BackgroundColor,
                    Prop::TextDecorationLine,
                    Prop::TextDecorationStyle,
                    Prop::TextDecorationColor,
                    Prop::TextDecorationThickness,
                    Prop::TextShadow,
                ] {
                    allowed[prop as usize] = pc[prop as usize].take();
                }
                spare.give(pc);
                let (ps, _) = compute_element(
                    &allowed,
                    &style,
                    &extra,
                    rem,
                    rlh,
                    false,
                    vp,
                    cq.units(vp),
                    fonts,
                    palette_rules,
                );
                let has = |p: Prop| allowed[p as usize].is_some();
                let mark = crate::HighlightStyle {
                    color: has(Prop::Color).then_some(ps.color),
                    background: has(Prop::BackgroundColor).then_some(ps.background_color),
                    decoration: has(Prop::TextDecorationLine).then_some((
                        ps.text_decoration_line,
                        ps.text_decoration_color,
                        ps.text_decoration_style,
                        ps.text_decoration_thickness,
                    )),
                    shadows: has(Prop::TextShadow).then_some(ps.text_shadow),
                };
                spare.give(allowed);
                out.set_target_text(el, std::sync::Arc::new(mark));
            }
        }
        if pseudo_noted && !noted {
            out.note_restyled(el);
        }
        if let Some(cascaded) = cascaded {
            spare.give(cascaded);
        }
        plain &= try_styles.is_empty()
            && style.position_try_fallbacks.is_empty()
            && style.animation.is_none()
            // A starting style is only kept until it is used.
            && !(sets.has_starting && style.transition.is_some())
            && parent_anim.is_none()
            && var_budget.refusals == refusals
            && !var_budget.document_exhausted();
        out.set_try_styles(el, (!try_styles.is_empty()).then_some(try_styles));
        let old_pseudos = pseudos_before;
        // Equal custom properties keep their map too: the elements below compare it by pointer.
        let vars = match out.vars_of(el) {
            Some(old) if old.same(&vars) => old.clone(),
            _ => vars,
        };
        let (old_extra, old_vars) =
            out.set_state(el, extra.clone(), vars.clone(), data.attr("class"));
        let computed = style.clone();
        // An equal style keeps the stored allocation, so the layout of a restyled page finds
        // the style it cached by pointer.
        let (same, old) = match out.shared(el) {
            Some(prev) if **prev == *style => (true, Some(prev.clone())),
            _ => (false, out.replace(el, style)),
        };
        let container = cq.enabled && !same && crate::container::changed(old.as_deref(), &computed)
            || cq.styles
                && old.as_ref().is_some_and(|old| {
                    old.font_size != computed.font_size
                        || old_vars.as_ref().is_none_or(|v| !v.ptr_eq(&vars))
                });
        // For what is below it.
        let alike = same
            || old
                .as_ref()
                .is_some_and(|old| only_loners_differ(old, &computed, out.inherits));
        // Shown from `display: none` (an incremental restyle; the stored style is the one
        // rendered, with the animated values): noted for `Transitions::after_style`, which then
        // knows that neither it nor its descendants had a before-change style (CSS Transitions
        // 2 §3.3). The after-change `display` decides:
        // an element hiding with a `display` transition is rendered, but not shown.
        let hidden = computed.display == crate::Display::None;
        let after_display = match out.anim_base(el, Prop::Display) {
            Some(crate::AnimValue::Display(d)) => *d,
            _ => computed.display,
        };
        let shown = after_display != crate::Display::None
            && old
                .as_ref()
                .is_some_and(|o| o.display == crate::Display::None);
        if shown {
            out.note_shown(el);
        }
        let font_units = crate::values::take_font_units() || shared_units;
        out.note_font_units(el, font_units);
        // A kept earlier allocation is only equal to the result, not a copy of it: children
        // compare their parent by id, so it gets an id of its own and is not offered.
        let result_id = if same {
            *next_id += 1;
            *next_id
        } else {
            result_id
        };
        if let (Some(var_used), Some(parent), Some(key), false) =
            (share_source, parent_result, share_key, same)
            && computed.position_try_fallbacks.is_empty()
        {
            share_cache.insert(ShareEntry {
                parent,
                matched,
                hints: hint_css,
                inline: inline_css.map(Box::from),
                rem: rem_bits,
                cq: cq_bits,
                var_used,
                style: computed,
                extra: extra.clone(),
                vars: vars.clone(),
                id: result_id,
                font_units,
                key,
                used: false,
            });
        }
        id_path.push(result_id);
        let same_vars = old_vars.as_ref().is_some_and(|v| v.ptr_eq(&vars));
        let same_but_vars = alike && old.is_some() && old_extra.as_ref() == Some(&extra);
        let influence = !(same_vars && same_but_vars);
        // Style queries ask for them anywhere, and a registration can end the inheritance.
        let var_change = old_vars
            .filter(|_| influence && same_but_vars && !container && !cq.styles && !*all_below)
            .and_then(|old| {
                if !matches!(last_change, Some((a, b, _)) if a.ptr_eq(&old) && b.ptr_eq(&vars)) {
                    let change = VarChange::new(&old, &vars, sheets)
                        .filter(|c| c.names().all(|n| registry.get(n).is_none()));
                    *last_change = Some((old, vars.clone(), change.map(Rc::new)));
                }
                last_change.as_ref()?.2.clone()
            });
        let keys = own_key.filter(|_| plain && !font_units);
        let keys = keys.map(|(own, parent)| Keys {
            own,
            parent,
            parts: parts.finish(),
        });
        input_path.push(out.set_inputs(el, keys, influence));
        var_path.push(vars);
        extra_path.push(extra);
        fl_frames.push(frame);
        stack.descend();
        self.rem = rem;
        self.rlh = rlh;
        self.generated_bytes = generated_bytes;
        self.auto_dir_budget = auto_dir_budget;
        self.fl_total = fl_total;
        Some(Visit {
            old,
            old_pseudos,
            influence: influence && var_change.is_none(),
            var_change,
            shown,
            hidden,
            container,
            kept: false,
        })
    }
}

/// `vp` with the extents made finite and sane, as the cascade uses it.
pub(crate) fn sane_viewport(vp: Viewport) -> Viewport {
    Viewport {
        width: sane_extent(vp.width),
        height: sane_extent(vp.height),
        device_pixel_ratio: vp.device_pixel_ratio,
    }
}

#[allow(clippy::too_many_arguments)]
fn run_with_budget(
    doc: &Document,
    sheets: &[&Stylesheet],
    vp: Viewport,
    containers: &crate::ContainerSizes,
    fonts: &dyn crate::FontMetricsSource,
    share: bool,
    anim: Option<&crate::Overrides>,
    env: Environment,
    before: Option<&StyledDocument>,
) -> (StyledDocument, Budget, u64, u64) {
    let vp = sane_viewport(vp);
    let env = env.sane();
    let mut out = StyledDocument::new(doc.len());
    out.set_scripting(env.scripting);
    let list = SheetList::new(doc, sheets);
    out.set_counter_styles(crate::CounterStyles::from_sheets_with_environment(
        list.document(),
        vp,
        &env,
    ));
    let sibling_index = SiblingIndex::build(doc);
    let kept = before
        .and_then(StyledDocument::inc)
        .filter(|inc| inc.vp == vp && inc.env == env && inc.sets.fits(doc, &list))
        .map(|inc| inc.sets.clone())
        .unwrap_or_else(|| crate::trees::KeptSets::build(doc, &list, vp, env, None));
    let sets = RuleSets::of(&list, kept.clone());
    // Custom properties: one random hash key per computation (see `varmap.rs`), and the
    // substitution budgets (see `custom.rs`).
    let mut pass = Pass::new(
        doc,
        &list,
        vp,
        fonts,
        containers,
        &mut out,
        &sibling_index,
        (MEDIUM_FONT_SIZE, 0.0, RandomState::new(), 0),
        sets,
        env,
    );
    if !share {
        pass = pass.without_sharing();
    }
    let has = crate::has::Answers::new(doc, &kept.features.has);
    pass.budget.set_names(has.names());
    if let Some(anim) = anim {
        pass = pass.with_animations(anim);
    }
    // Iterative pre-order walk of the flat tree: parents are always computed before their children, and
    // arbitrarily deep trees cannot overflow the call stack. Template contents are walked after
    // the tree that holds them, each as its own root: their elements are styled without element
    // ancestors, and visiting them in place would empty the ancestor path that the elements
    // after the `<template>` still need.
    let mut starts = vec![doc.root()];
    let mut next_start = 0;
    let mut stack = Vec::new();
    while let Some(&start) = starts.get(next_start) {
        next_start += 1;
        stack.push(start);
        while let Some(n) = stack.pop() {
            if n != start && matches!(doc.data(n), lode_dom::NodeData::TemplateContents) {
                starts.push(n);
                continue;
            }
            pass.visit(n);
            let first = stack.len();
            stack.extend(doc.flat_children(n));
            stack[first..].reverse();
        }
    }
    let (tried, hits) = (pass.share_tried, pass.share_hits);
    let has_first_line = pass.met_first_line();
    let registry = std::mem::take(&mut pass.registry);
    let scope_tests = pass.scope_tests();
    let (var_budget, capped, rem, rlh, generated_bytes, hasher) = pass.finish();
    let ok = !capped && !has_first_line && crate::scope::incremental(sheets);
    // A full restyle: the before-change custom property values come from the document this
    // restyle replaces (the stored maps keep the hash key they were computed with).
    if out.has_transitions()
        && let Some(old) = before
        && let Some(old_inc) = old.inc()
    {
        let old_hasher = old_inc.hasher.clone();
        let mut updates = Vec::new();
        for n in doc.descendants(doc.root()) {
            let Some(t) = out.shared(n).and_then(|s| s.transition.as_deref()) else {
                continue;
            };
            if !t.has_variables() {
                continue;
            }
            let Some(vars) = old.vars_of(n) else {
                continue;
            };
            let values = t.before_values(vars, &registry, &old_hasher);
            if !values.is_empty() {
                updates.push((n, values));
            }
        }
        for (n, values) in updates {
            out.set_before_vars(n, values);
        }
    }
    out.set_inc(IncState {
        registry,
        hasher,
        rem,
        rlh,
        vp,
        env,
        generated_bytes,
        scope_tests,
        features: kept.features.clone(),
        sheets: sheets.iter().map(|&s| s.clone()).collect(),
        sets: kept,
        has,
        forms: None,
        sizes: crate::needs_container_pass(doc, sheets)
            .then(|| std::sync::Arc::new(containers.clone())),
        ok,
    });
    (out, var_budget, tried, hits)
}

#[cfg(test)]
mod bucket_tests {
    use super::*;

    #[test]
    fn a_class_that_every_selector_has_does_not_gather_them() {
        let css: String = (0..100)
            .map(|i| format!(".dir.x{i}, .x{i}.dir.y {{ color: red }}"))
            .collect();
        let sheet = crate::parse_stylesheet(&css, Origin::Author);
        let mut b = Buckets::default();
        for sel in sheet.rules.iter().flat_map(|r| &r.selectors) {
            b.insert(
                sel,
                Entry {
                    sheet: 0,
                    rule: 0,
                    sel: 0,
                },
            );
        }
        assert_eq!(b.by_class.values().map(Vec::len).sum::<usize>(), 200);
        assert!(b.by_class.values().all(|list| list.len() <= 3));
    }
}
